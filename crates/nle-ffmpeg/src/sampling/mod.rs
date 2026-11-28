//! Packed frame/audio sampling with a content-addressed cache.
//!
//! Analysis sidecars want *arrays*, not a stream of JPEGs: one RGB24 buffer
//! per sampled frame, one interleaved s16le buffer per audio range. This module
//! turns a [`FrameSpec`] or [`AudioSpec`] into exactly that, sampling through
//! ffmpeg and caching the packed result under a caller-chosen root.
//!
//! The cache is content-addressed the same way proxies are (`proxy.rs`):
//!
//! ```text
//! key = H(version, kind, spec params, canonical source, source size + mtime)
//! ```
//!
//! so editing the spec or replacing the source file misses; an unchanged source
//! hits without touching ffmpeg. Entries are `<key:016x>.raw` (the packed
//! bytes) plus `<key:016x>.json` (the validation metadata). The raw file is
//! written first and the metadata last, so a crash between the two leaves an
//! entry that is ignored and rewritten, never a half-file that is served.
//!
//! When the source has been removed, the key can no longer be recomputed (its
//! mtime/size are part of it). The cache then falls back to scanning entry
//! metadata for the newest generation matching the source + spec and serves it
//! — which is what makes an offline analysis pass possible. Metadata spells
//! the source with `to_string_lossy()`, so a non-UTF-8 path can only be found
//! offline through the lossy form; the key itself hashes the exact `Path`.
//!
//! Sampling buffers the whole result in memory (`width × height × 3` bytes per
//! frame; `samples × channels × 2` bytes of audio). The sampler itself refuses
//! a request over [`MAX_SAMPLE_BYTES`] or [`MAX_SAMPLE_FRAMES`], and an exact
//! frame request over [`MAX_INDEX_FRAMES`], before it spawns ffmpeg: a caller
//! cannot exhaust memory by asking for a large window.

use std::path::PathBuf;
use std::process::ExitStatus;

use thiserror::Error;

/// Bump when the *meaning* of a sample changes (a different pixel format, a
/// different resampler, a different truncation rule, a new way to pick
/// frames). Old entries are then unreachable instead of being served as if
/// they were the new thing.
///
/// The constant lives in `nle-core::analysis` because products record it; this
/// re-export keeps the sampler's public spelling.
pub use nle_core::analysis::SAMPLE_VERSION;

mod cache;
mod ffmpeg;
mod meta;
mod packed;
mod spec;
pub use cache::{SampleCache, SampleEntry};
pub use meta::{SampleData, SampleMeta};
pub use packed::{AudioSample, FrameSample};
pub use spec::{AudioSpec, FrameMode, FrameSpec, samples_in};

#[cfg(test)]
use cache::tmp_name;
#[cfg(test)]
use ffmpeg::{audio_args, frame_args, rate_arg};
#[cfg(test)]
use spec::product_floor;

/// The largest packed payload one request may buffer (256 MiB).
pub const MAX_SAMPLE_BYTES: u64 = 256 * 1024 * 1024;

/// The largest number of frames one frame request may name, independent of
/// their size. A grid of a thousand 8×8 frames is harmless; a million of them
/// is not worth the metadata.
pub const MAX_SAMPLE_FRAMES: u64 = 100_000;

/// The largest number of source frames one exact-frame (index) request may
/// name. `select=eq(n,…)+…` is a single left-deep expression, and ffmpeg's
/// expression parser stops at about 100 terms; 96 leaves margin across
/// builds. Sample a grid for a longer range.
pub const MAX_INDEX_FRAMES: u64 = 96;

/// Why a sampling request was refused or failed.
// `rustfmt::skip` (and inline field docs below) keeps the grandfathered
// code-line count in `scripts/line-budget.txt`; docs must not grow it.
#[derive(Debug, Error)] #[rustfmt::skip]
pub enum SampleError {
    /// The source file is missing and the cache has no matching generation.
    #[error("no such file: {0}")]
    MissingFile(String),
    /// The spec is internally inconsistent (negative window, zero size, …).
    #[error("invalid sampling spec: {0}")]
    InvalidSpec(String),
    /// The packed payload would exceed [`MAX_SAMPLE_BYTES`].
    #[error("sample is too large: {what} needs {bytes} bytes (limit {limit})")]
    TooLarge {
        /// What was requested, for the notice ("1000 frames at 640×480").
        what: String,
        /// The packed size the request would buffer.
        bytes: u64,
        /// The limit that was exceeded.
        limit: u64,
    },
    /// The request names more frames than [`MAX_SAMPLE_FRAMES`].
    #[error("sample is too large: {frames} frames (limit {limit})")]
    TooManyFrames { /** The number of frames requested. */ frames: u64, /** The limit that was exceeded. */ limit: u64 },
    /// An exact-frame request names more frames than [`MAX_INDEX_FRAMES`].
    #[error(
        "an exact-frame request names {frames} frames (limit {limit}); sample a grid for a longer range"
    )]
    TooManyIndices { /** The number of source frames requested. */ frames: u64, /** The limit that was exceeded. */ limit: u64 },
    /// An exact-frame request ran past the end of the media.
    #[error(
        "requested {requested} exact source frames but only {packed} are in {path}; the media ends before the last index"
    )]
    ShortIndex {
        /// How many source frames the request named.
        requested: u64,
        /// How many frames ffmpeg actually returned.
        packed: u64,
        /// The source path, for the message.
        path: String,
    },
    /// The ffmpeg process could not be spawned.
    #[error("could not run ffmpeg: {0}")]
    Spawn(#[from] std::io::Error),
    /// ffmpeg ran but exited non-zero.
    #[error("ffmpeg failed ({status}): {message}")]
    Ffmpeg { /** The process's exit status. */ status: ExitStatus, /** The tail of ffmpeg's stderr. */ message: String },
    /// ffmpeg's payload length is not a whole number of frames/samples.
    #[error("ffmpeg returned {bytes} bytes, not a whole number of {unit}-byte samples")]
    Ragged { /** The payload length ffmpeg produced. */ bytes: usize, /** The frame or sample size that does not divide it. */ unit: usize },
    /// ffmpeg produced no payload for the requested range.
    #[error("ffmpeg produced no {what} for {path} — is the range past the end of the media?")]
    Empty { /** The kind of payload that was expected ("frames", "audio"). */ what: &'static str, /** The source path, for the message. */ path: String },
    /// The cached payload or metadata could not be written.
    #[error("could not write the sample cache at {path}: {error}")]
    CacheIo {
        /// The path that could not be written.
        path: PathBuf,
        /// The underlying filesystem error.
        #[source]
        error: std::io::Error,
    },
    /// The cache metadata could not be serialized.
    #[error("could not encode sample cache metadata: {0}")]
    CacheEncode(String),
}

#[cfg(test)]
mod tests;
