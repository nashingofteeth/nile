//! The clip expert's typed refusals.

use std::path::PathBuf;
use std::time::Duration;

use nle_core::ProjectError;
use nle_core::jobs::JobState;
use nle_expert_kit::{ContextError, StoreError};
use thiserror::Error;

/// Why a selection, proposal or delivery could not finish.
#[derive(Debug, Error)]
pub enum Error {
    /// The kit's connected session refused or failed the call.
    #[error(transparent)]
    Context(#[from] ContextError),
    /// The expert-owned artifact store refused a path.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// The project's id allocator or timeline refused the plan.
    #[error(transparent)]
    Project(#[from] ProjectError),
    /// A fixture or report JSON document did not parse.
    #[error("parsing {path}: {detail}")]
    Json {
        /// The document that failed.
        path: PathBuf,
        /// The parser's message.
        detail: String,
    },
    /// A file or directory operation failed.
    #[error("{path}: {detail}")]
    Io {
        /// The path involved.
        path: PathBuf,
        /// The operating-system error.
        detail: String,
    },
    /// The project holds no transcript to mine.
    #[error("no transcript is stored in the project's analysis state")]
    NoTranscript,
    /// No transcript run produced a usable candidate.
    #[error("no transcript run covers a pooled video asset")]
    NoCandidate,
    /// The chosen window is shorter than one whole frame on the target
    /// sequence.
    #[error("the candidate window is shorter than one whole frame on the target sequence")]
    ShortCandidate,
    /// The named asset is not in the project's pool.
    #[error("asset {0:?} is not pooled")]
    MissingAsset(String),
    /// A transcript points at an asset without a picture.
    #[error("asset #{asset} has no picture, so it cannot become a clip")]
    NoVideoAsset {
        /// The pooled asset id.
        asset: u32,
    },
    /// A sequence has no video track and the plan cannot add one.
    #[error("sequence #{sequence} has no video track")]
    NoVideoTrack {
        /// The sequence id.
        sequence: u32,
    },
    /// The project has no sequence to derive from or create a clip in.
    #[error("the project has no sequence")]
    NoSequence,
    /// The sequence has no frame rate yet, so a derive inherits `None` and the
    /// intent's export has no grid to render on. A pasted clip does not fill
    /// the rate (only `nile add` or an explicit sequence fps does).
    #[error(
        "the sequence has no frame rate; set its fps explicitly (a pasted base clip does not set it)"
    )]
    NoBaseRate,
    /// An output path would leave the expert workspace.
    #[error("output {0} must stay inside the expert workspace")]
    OutsideWorkspace(PathBuf),
    /// The deliverable path is already taken.
    #[error("deliverable {0:?} already exists; remove it before delivering")]
    OutputExists(PathBuf),
    /// Job submission or rendering failed.
    #[error("job #{id} ended {state:?}{detail}")]
    JobFailed {
        /// The job id.
        id: u64,
        /// The terminal state.
        state: JobState,
        /// The renderer's message, when it left one.
        detail: String,
    },
    /// The job did not reach a terminal state before the deadline.
    #[error("job #{id} did not finish within {timeout:?}")]
    JobTimeout {
        /// The job id.
        id: u64,
        /// The caller's deadline.
        timeout: Duration,
    },
    /// A command line value was not an exact rational or usable time.
    #[error("{0}")]
    Invalid(String),
}
