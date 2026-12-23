//! Durable render jobs, owned by `nile serve`.
//!
//! A job is a record plus a **snapshot of the project at submit time**:
//! `.nile/<project-id>/jobs/<id>/job.json` and `…/project.json`. The snapshot is
//! what the renderer reads, so an edit made while the job is queued or
//! running cannot change the deliverable (or its render report). Both files
//! are written through a temp file and renamed into place, so a crash leaves
//! either the old complete file or none — never a half-written one.
//!
//! This module is pure data and file I/O: no processes, no renderer. The
//! queue that runs jobs lives in `nle-cli`; the wire types reuse these
//! structs so a job has one spelling on disk and on the wire.
//!
//! ## States
//!
//! `queued` is durable; a restart keeps it. `running` is not resumed: on
//! startup [`JobStore::recover`] marks it `interrupted`, because a half-run
//! ffmpeg child is gone and silently retrying could overwrite a deliverable a
//! human already inspected. Terminal states (`done`, `failed`, `cancelled`,
//! `interrupted`) are final.
//!
//! ## Retention and crash temps
//!
//! [`prune_plan`] is a pure plan over **terminal** records (the queue executes
//! it, so `nile serve` stays the one writer). [`JobStore::sweep_temps`] runs
//! at startup: it deletes only the exact [`partial_path`]/[`copy_path`] temps a
//! terminal record names, never a glob, so a live export's temp and an
//! unexplained file are both left alone.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::path::PathBuf;

mod retention;
mod store;

pub use retention::{DAY_SECS, prune_plan, prune_plan_in_batch};
pub use store::{JobStore, TempSweep, copy_path, now_secs, output_identity, partial_path};

/// The on-disk job schema. Local state, no migrations: a different version is
/// rejected with a clear error and the fix is to delete the job directory.
/// v2 adds the optional batch id/group to the record.
pub const JOB_VERSION: u32 = 2;
/// File name of a job's record inside its directory.
pub const JOB_FILE: &str = "job.json";
/// File name of the project snapshot a job renders.
pub const SNAPSHOT_FILE: &str = "project.json";

/// The high-water mark for job ids. It lives beside the job directories so
/// removing (or pruning) the highest id cannot make `next_id` recycle it: a
/// stale client's `job.get 3` must not find a newer job.
const NEXT_ID_FILE: &str = ".next-id";

/// Why a job record could not be read, written, or found.
#[derive(Debug, thiserror::Error)]
#[rustfmt::skip] pub enum JobError {
    /// Reading or writing a job file failed.
    #[error("job store io ({path}): {source}")]
    Io {
        /// The file that failed.
        path: PathBuf,
        /// The OS error.
        #[source]
        source: std::io::Error,
    },
    /// A job file is not valid JSON for the schema.
    #[error("job store json ({path}): {source}")]
    Json {
        /// The file that failed.
        path: PathBuf,
        /// The serde error.
        #[source]
        source: serde_json::Error,
    },
    /// The job's [`JOB_VERSION`] differs from this build's.
    #[error(
        "job {path} has schema version {found}; this build reads {supported} — delete the job directory"
    )]
    Version {
        /// Path of the offending record.
        path: PathBuf,
        /// Version found on disk.
        found: u32,
        /// Version this build reads.
        supported: u32,
    },
    /// No job with that id.
    #[error("job #{0} not found")]
    NotFound(u64),
    /// The persisted high-water mark is corrupt.
    #[error(
        "job id high-water mark {path} is not a positive integer — repair it before submitting jobs"
    )]
    NextId { /** Path of the high-water-mark file. */ path: PathBuf },
    /// The snapshot names a sequence the project does not have.
    #[error("sequence #{0} not found")]
    Sequence(u32),
    /// The project would not load back, so it must not become a snapshot.
    #[error("job snapshot refused: {0}")]
    Project(#[from] crate::project::ProjectError),
}

impl JobError {
    fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }

    fn json(path: impl Into<PathBuf>, source: serde_json::Error) -> Self {
        Self::Json {
            path: path.into(),
            source,
        }
    }
}

/// One job's lifecycle. Serialized as `snake_case`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    /// Submitted, not started.
    #[default]
    Queued,
    /// Currently rendering.
    Running,
    /// Rendered successfully.
    Done,
    /// The render failed; see [`JobRecord::error`].
    Failed,
    /// Cancelled by a client.
    Cancelled,
    /// The server stopped mid-render; never resumed.
    Interrupted,
}

impl JobState {
    /// Whether the job will not change again.
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            JobState::Done | JobState::Failed | JobState::Cancelled | JobState::Interrupted
        )
    }

    /// The serialized `snake_case` label.
    pub fn label(self) -> &'static str {
        match self {
            JobState::Queued => "queued",
            JobState::Running => "running",
            JobState::Done => "done",
            JobState::Failed => "failed",
            JobState::Cancelled => "cancelled",
            JobState::Interrupted => "interrupted",
        }
    }
}

/// A quality tier. The names match the CLI's `--preset` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportPreset {
    /// Fast, low-quality preview.
    Preview,
    /// The default quality/speed balance.
    #[default]
    Balanced,
    /// Best quality.
    Max,
}

impl ExportPreset {
    /// The serialized `snake_case` label.
    pub fn label(self) -> &'static str {
        match self {
            ExportPreset::Preview => "preview",
            ExportPreset::Balanced => "balanced",
            ExportPreset::Max => "max",
        }
    }
}

/// The export knobs a job carries.
///
/// Deliberately narrow: an explicit engine (`--encoder`), a hardware bitrate,
/// a chunk-worker count and the chunk cache are **not** part of the job DTO
/// yet. A job renders one graph (the cancellable path), so a parallel option
/// would be a promise the queue does not keep. Add them with the scheduler
/// rework, not speculatively.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobExport {
    /// Quality tier.
    #[serde(default)]
    pub preset: ExportPreset,
    /// Constant-rate factor, when the caller chose one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crf: Option<u8>,
    /// The encoder's own preset name (`fast`, `medium`, an SVT-AV1 number);
    /// the engine stays the tier's choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoder_preset: Option<String>,
}

/// Render progress in output frames. `total` may be 0 before the first
/// probe; clients must not divide by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobProgress {
    /// Frames rendered so far.
    pub done: u64,
    /// Total frames, or 0 before the first probe.
    pub total: u64,
}

impl JobProgress {
    /// Completed fraction in `[0, 1]`; 0 while `total` is unknown.
    pub fn fraction(self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            (self.done as f64 / self.total as f64).clamp(0.0, 1.0)
        }
    }
}

/// One durable job. Paths are absolute when created by the server.
///
/// Unknown fields are tolerated on purpose: a record written by a newer build
/// must still parse far enough to reach the [`JOB_VERSION`] check instead of
/// failing with a generic JSON error.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobRecord {
    /// Schema version ([`JOB_VERSION`]).
    pub version: u32,
    /// Job id, never reused.
    pub id: u64,
    /// Client-chosen batch id/group, when submitted as part of a batch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch: Option<BatchId>,
    /// Current lifecycle state.
    pub state: JobState,
    /// The project revision the snapshot was taken at: what the render report
    /// records, not whatever the live project says when the job finishes.
    pub revision: u64,
    /// The sequence the snapshot was rendering.
    pub sequence: u32,
    /// Where the render is written.
    pub output: PathBuf,
    /// Export knobs.
    #[serde(default)]
    pub export: JobExport,
    /// Creation time, epoch seconds.
    pub created_at: u64,
    /// Start time, epoch seconds, once it began.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    /// Finish time, epoch seconds, once it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
    /// Render progress.
    #[serde(default)]
    pub progress: JobProgress,
    /// The retained render report (`<output>.report.json`), when a render
    /// produced one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<PathBuf>,
    /// Why the job failed, was cancelled or was interrupted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The project snapshot beside the record.
    pub snapshot: PathBuf,
}

impl JobRecord {
    /// A short one-line summary for `nile job ls` and the TUI row.
    pub fn summary(&self) -> String {
        let pct = (self.progress.fraction() * 100.0).round() as u32;
        match self.state {
            JobState::Running => format!("#{} running {pct}%", self.id),
            JobState::Queued => format!("#{} queued", self.id),
            state => format!("#{} {}", self.id, state.label()),
        }
    }
}

/// A client-chosen batch id/group: 1–64 ASCII letters, digits, `.`, `_` or
/// `-`. A newtype keeps malformed ids off records and the wire; serde and
/// `FromStr` share the same validation.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BatchId(String);

impl BatchId {
    /// Longest accepted batch id.
    pub const MAX_LEN: usize = 64;

    /// Parse and validate a batch id.
    pub fn parse(raw: &str) -> Result<Self, &'static str> {
        let valid = !raw.is_empty()
            && raw.len() <= Self::MAX_LEN
            && raw
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'));
        if !valid {
            return Err("batch id must be 1-64 ASCII letters, digits, '.', '_' or '-'");
        }
        Ok(Self(raw.to_string()))
    }

    /// The validated id.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for BatchId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::str::FromStr for BatchId {
    type Err = &'static str;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        Self::parse(raw)
    }
}

impl Serialize for BatchId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for BatchId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).map_err(serde::de::Error::custom)
    }
}

/// The result of [`JobStore::recover`].
#[derive(Debug)]
pub struct Recovery {
    /// Every readable record after recovery, oldest id first.
    pub jobs: Vec<JobRecord>,
    /// Only the records this call flipped `running` → `interrupted`.
    pub interrupted: Vec<JobRecord>,
    /// Corrupt or newer records the store skipped (directories untouched).
    pub skipped: Vec<JobError>,
}

#[cfg(test)]
mod tests;
