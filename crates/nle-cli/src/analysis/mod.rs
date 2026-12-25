//! The analysis sidecar: an NDJSON host and the hidden analyzer.
//!
//! `nile analysis analyze` samples a window through
//! [`nle_ffmpeg::sampling::SampleCache`], creates a
//! staging directory under `cache/analysis/staging/`, and spawns this same
//! binary's hidden `analysis-analyzer` subcommand. The two speak one UTF-8
//! JSON object per line on the child's stdin/stdout — **not** a JSON-RPC
//! envelope — and packed bytes never travel on the wire, only paths.
//!
//! The analyzer reads the sample's metadata first (it is authoritative for
//! shape), cross-checks the request's window, and writes exactly one canonical
//! product into the staging directory. The host caps the control line and the
//! product, re-parses and re-hashes the product, checks its sample identity
//! against the entry it requested, and only then renames it into
//! `analysis/products/a1-…`. A failure leaves the sample cache and the project
//! untouched.
//!
//! The line reader is bounded: [`MAX_CONTROL_LINE`] is a hard cap, not a
//! truncation point. That is why it is hand-rolled over [`BufRead::fill_buf`]
//! instead of `read_until`: `read_until` would grow a `Vec` without a limit
//! and a hostile child could exhaust the host's memory before the cap is
//! checked.
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use nle_core::Seconds;
use nle_core::analysis::{
    AnalysisProduct, AnalyzerInfo, AudioWindowLevel, BoxRect, DetectedBox, FrameBoxes,
    ProductResult, ProductSample, SampleGrid, SourceSignature, SubjectKey, sort_detected_boxes,
};
use nle_ffmpeg::sampling::{
    AudioSpec, FrameMode, FrameSpec, MAX_SAMPLE_BYTES, SAMPLE_VERSION, SampleData, SampleEntry,
    SampleMeta, samples_in,
};
use nle_store::ProductStore;
use serde::Serialize;
use serde::de::DeserializeOwned;
use thiserror::Error;
/// The host/child sidecar protocol. v4 added the external task (an analyzer's
/// own opaque payload); v3 added audio levels.
const PROTOCOL: u32 = 4;

/// One control line may not exceed this many bytes. A longer line is fatal —
/// never truncated, because half a JSON object is not a smaller request.
pub(crate) const MAX_CONTROL_LINE: usize = 1024 * 1024;

/// The host's default cap for one staged product.
pub(crate) const DEFAULT_MAX_PRODUCT_BYTES: u64 = 256 * 1024 * 1024;

/// The host's sample budget. The sampler now has its own byte/frame caps;
/// this keeps the CLI's refusal message before the cache and ffmpeg are
/// touched, and is the same number so the two cannot drift.
pub(crate) const MAX_SAMPLE_BUDGET: u64 = MAX_SAMPLE_BYTES;

/// The one file an analyzer may report and the host may adopt.
const PRODUCT_FILE: &str = "product.json";

/// What the bundled child calls itself in `hello`. The product identity is
/// per task (mean luma keeps its stable name so old addresses do not move).
const BUILTIN_NAME: &str = "nile-builtin";
const BUILTIN_VERSION: u32 = 2;

/// The mean-luma product identity. Stable: changing it would move every
/// existing `a1-…` address.
const MEAN_LUMA_NAME: &str = "mean-luma";
const MEAN_LUMA_VERSION: u32 = 1;

/// The bundled deterministic subject-box identity.
const SUBJECT_NAME: &str = "color-boxes";
const SUBJECT_VERSION: u32 = 1;

/// The bundled level analyzer's product identity.
const AUDIO_NAME: &str = "audio-levels";
const AUDIO_VERSION: u32 = 1;

/// What one analyze call asks the child to compute. The wire tag is the same
/// name the hello advertises in `tasks`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Task {
    MeanLuma,
    SubjectBoxes {
        labels: Vec<String>,
        floor_milli: u32,
    },
    /// RMS/peak over windows of `window_samples` per channel.
    AudioLevels {
        window_samples: u64,
    },
    /// An analyzer-defined task. `name` is the capability the child advertises
    /// in `hello.tasks`; `params` is opaque JSON (nile never interprets it).
    /// `window_samples` is the host-normalized audio window for an audio
    /// input, so a child does not have to convert a rational time itself.
    External {
        name: String,
        params: serde_json::Value,
        window_samples: Option<u64>,
    },
}

impl Task {
    pub(crate) fn wire_name(&self) -> &str {
        match self {
            Task::MeanLuma => "mean_luma",
            Task::SubjectBoxes { .. } => "subject_boxes",
            Task::AudioLevels { .. } => "audio_levels",
            Task::External { name, .. } => name,
        }
    }

    /// The product identity the bundled analyzer writes for this task.
    fn builtin_analyzer(&self) -> AnalyzerInfo {
        match self {
            Task::MeanLuma => AnalyzerInfo {
                name: MEAN_LUMA_NAME.to_string(),
                version: MEAN_LUMA_VERSION,
            },
            Task::SubjectBoxes { .. } => AnalyzerInfo {
                name: SUBJECT_NAME.to_string(),
                version: SUBJECT_VERSION,
            },
            Task::AudioLevels { .. } => AnalyzerInfo {
                name: AUDIO_NAME.to_string(),
                version: AUDIO_VERSION,
            },
            // Only the hidden child's external test double reaches this: a
            // real task is an external executable with its own identity.
            Task::External { .. } => AnalyzerInfo {
                name: BUILTIN_NAME.to_string(),
                version: BUILTIN_VERSION,
            },
        }
    }
}

/// Which packed sample a run analyzes. One enum keeps the frame and audio
/// paths from drifting: the wire request, the input kind, and the adoption
/// cross-check all dispatch on the same value.
#[derive(Debug, Clone, Copy)]
pub(crate) enum SampleRequest<'a> {
    Frames(&'a FrameSpec),
    Audio(&'a AudioSpec),
}

impl SampleRequest<'_> {
    fn kind(self) -> &'static str {
        match self {
            SampleRequest::Frames(_) => "frames",
            SampleRequest::Audio(_) => "audio",
        }
    }
}

/// Where the analyzer process comes from. The external path is explicit and
/// absolute: no PATH search, no `nile.json` entry can name an executable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Analyzer {
    Bundled,
    External(PathBuf),
}

/// The wire `error.code` values. Unknown codes are a protocol error, not a
/// message to guess at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ErrorCode {
    BadRequest,
    Unsupported,
    Io,
    CorruptInput,
    Internal,
}

impl ErrorCode {
    fn as_str(self) -> &'static str {
        match self {
            ErrorCode::BadRequest => "bad_request",
            ErrorCode::Unsupported => "unsupported",
            ErrorCode::Io => "io",
            ErrorCode::CorruptInput => "corrupt_input",
            ErrorCode::Internal => "internal",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "bad_request" => Some(ErrorCode::BadRequest),
            "unsupported" => Some(ErrorCode::Unsupported),
            "io" => Some(ErrorCode::Io),
            "corrupt_input" => Some(ErrorCode::CorruptInput),
            "internal" => Some(ErrorCode::Internal),
            _ => None,
        }
    }
}

#[derive(Debug, Error)]
pub(crate) enum SidecarError {
    #[error("analysis io: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid analyzer request: {0}")]
    BadRequest(String),
    #[error("unsupported analyzer request: {0}")]
    Unsupported(String),
    #[error("corrupt analyzer input: {0}")]
    CorruptInput(String),
    #[error("invalid analyzer product: {0}")]
    Product(String),
    #[error("analyzer protocol: {0}")]
    Protocol(String),
    #[error("analyzer is too large: {0}")]
    RequestTooLarge(String),
    #[error("analyzer line is {bytes} bytes (limit {limit})")]
    OversizedLine { bytes: usize, limit: usize },
    #[error("analyzer failed ({code:?}): {message}")]
    Analyzer { code: ErrorCode, message: String },
}

impl SidecarError {
    /// The wire code an analyzer-side failure maps to. Host-only failures are
    /// `internal`: they are our bug (or a broken child), not the request's.
    fn code(&self) -> ErrorCode {
        match self {
            SidecarError::BadRequest(_) | SidecarError::RequestTooLarge(_) => ErrorCode::BadRequest,
            SidecarError::Unsupported(_) => ErrorCode::Unsupported,
            SidecarError::CorruptInput(_) => ErrorCode::CorruptInput,
            SidecarError::Io(_) => ErrorCode::Io,
            SidecarError::Analyzer { code, .. } => *code,
            SidecarError::Product(_)
            | SidecarError::Protocol(_)
            | SidecarError::OversizedLine { .. } => ErrorCode::Internal,
        }
    }
}

mod host;
mod run;
mod sidecar;
mod tasks;
mod wire;

pub(crate) use host::{StageDir, check_sample_budget, prune, run_sidecar, sample_cache_dir};
pub(crate) use run::{
    AnalysisSource, ExternalInput, audio_spec, confidence_floor, frame_spec, is_request_error,
    normalize_labels, run_audio, run_external, run_frames,
};
pub(crate) use sidecar::run_analyzer;

#[cfg(test)]
mod tests;
