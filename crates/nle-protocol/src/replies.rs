//! Reply payloads shared by several methods.

use serde::{Deserialize, Serialize};

use nle_core::jobs::JobRecord;
use nle_core::{Intent, ProjectDiff, Seconds};

use crate::call::Outcome;

/// `job.prune` result: the terminal job ids the server deleted, oldest first,
/// plus any it could not delete (the pass continues past a failure).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobPruneReply {
    /// The terminal job ids deleted, oldest first.
    pub removed: Vec<u64>,
    /// Terminal jobs whose directory could not be deleted, with the reason.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<JobPruneFailure>,
}

/// One terminal job a prune pass could not delete.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobPruneFailure {
    /// The job id.
    pub id: u64,
    /// Why its directory could not be deleted.
    pub error: String,
}

/// `intent.apply` result: the applied intent plus the edit's outcome.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IntentApplied {
    /// The intent, now `applied`.
    pub intent: Intent,
    /// Every sequence the apply created, in apply order.
    #[serde(default)]
    pub sequences: Vec<u32>,
    /// The project edit's outcome fields.
    #[serde(flatten)]
    pub outcome: Outcome,
}

/// `playhead.set` result: where the cursor landed and the session metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayheadReply {
    /// The project revision after the call.
    pub revision: u64,
    /// The active sequence's undo depth.
    pub depth: u64,
    /// Where the playhead landed, in exact rational seconds.
    #[serde(with = "nle_core::time::rational_ser")]
    pub at: Seconds,
}

/// `job.list` result. Jobs are server state, not model state: `revision` is
/// the live project revision purely so a client can correlate the two.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobList {
    /// The live project revision.
    pub revision: u64,
    /// Every durable job, oldest first.
    pub jobs: Vec<JobRecord>,
}

impl JobList {
    /// Build a `job.list` reply.
    pub fn new(revision: u64, jobs: Vec<JobRecord>) -> Self {
        Self { revision, jobs }
    }
}

/// One place an asset is used. Segment ids are only unique within a sequence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaUsage {
    /// The sequence id, from `sequence.list` — not an array index.
    pub sequence: u32,
    /// A clip or transition id, as stored in that sequence.
    pub segment: u32,
}

/// The content address returned by `analysis.add`/`detect`/`audio`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnalysisHash {
    /// The content-address hash (`t1-…` or `a1-…`).
    pub hash: String,
}

/// A stored transcription and its optional diarization product.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscribeReply {
    /// The transcript's content address (`t1-…`).
    pub transcript: String,
    /// The turns JSONL path, when `diarize` ran or reused one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turns: Option<std::path::PathBuf>,
}

/// `action.preview` result: the would-be outcome, a structural diff and the
/// clamp warnings a real apply would have to repair. The outcome fields are
/// flattened, so the JSON stays the same flat shape as before.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Preview {
    /// The outcome the batch would produce.
    #[serde(flatten)]
    pub outcome: Outcome,
    /// The structural project diff the batch would make.
    pub diff: ProjectDiff,
    /// Clamp repairs a real apply would have to make.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}
