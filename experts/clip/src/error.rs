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
    /// A local simulation of the program delete was refused.
    #[error(transparent)]
    Edit(#[from] nle_core::EditError),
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
    /// The selection exists but holds no single-span clip the planner can paste.
    #[error("the selection has no single-span clip; mine again or pass --no-selection")]
    NoSelectionCandidate,
    /// The selection's window has no transcript words left after clamping.
    #[error("the selected window has no transcript words; mine again or pass --no-selection")]
    NoSelectionWords,
    /// The selection names a transcript the project no longer stores.
    #[error("the selection's transcript is not stored (re-run select)")]
    MissingTranscript,
    /// The selection file declares a schema this build does not read.
    #[error("selection schema {found:?} is unsupported; re-run select")]
    SelectionSchema {
        /// The schema found in the file.
        found: String,
    },
    /// An explicit `--selection` path does not exist.
    #[error("selection {path}: no such file (use --no-selection for the picker)")]
    MissingSelection {
        /// The path the caller asked for.
        path: std::path::PathBuf,
    },
    /// A selection names an asset that is not the pooled file it claims.
    #[error("selection asset {name:?} is not pooled, or changed since mining (re-run select)")]
    StaleSelection {
        /// The asset file name recorded by the selection.
        name: String,
    },
    /// A stored transcript has no words the selection helpers can use.
    #[error("the transcript has no usable words to mine")]
    EmptyTranscript,
    /// A model call or its answer failed.
    #[error("{0}")]
    Mining(String),
    /// A review call or its ranking failed.
    #[error("review: {0}")]
    Review(String),
    /// A child process did not finish before the deadline.
    #[error("{program} did not finish within {timeout:?}")]
    ProcessTimeout {
        /// The child that overran.
        program: String,
        /// The caller's deadline.
        timeout: Duration,
    },
    /// A child tool could not be started (a missing interpreter, for example).
    #[error("starting {program}: {detail}")]
    ToolStart {
        /// The program that failed to start.
        program: String,
        /// The operating-system error.
        detail: String,
    },
    /// A child tool ran but exited non-zero.
    #[error("{program} failed ({status}): {detail}")]
    ToolFailed {
        /// The program that failed.
        program: String,
        /// Its exit status.
        status: String,
        /// Its stderr (trimmed), or a short note when it wrote none.
        detail: String,
    },
    /// The CV sidecar script is not where the caller (or the build) put it.
    #[error("visual_cv script not found: {path} (pass --cv-script or set CLIPGEN_CV_SCRIPT)")]
    MissingCvScript {
        /// The path that was tried.
        path: PathBuf,
    },
    /// `nile frames` left no usable evidence directory or manifest.
    #[error("nile frames wrote no frame evidence in {path}")]
    MissingCvFrames {
        /// The directory that was sampled.
        path: PathBuf,
    },
    /// The sidecar emitted a document this build cannot read.
    #[error("visual_cv output: {0}")]
    CvJson(String),
    /// The sidecar reported no face detector, so the rows cannot answer a
    /// crop/speaker question.
    #[error(
        "visual_cv found no face detector (facesAvailable:false); install OpenCV's YuNet/Haar backend or pass --face-model (use --allow-no-faces only for luma/motion-only rows)"
    )]
    NoFaceDetector,
    /// The sidecar produced no rows for the sampled window.
    #[error("visual_cv returned no per-frame rows for the sampled window")]
    EmptyCvFrames,
    /// `nile sheet` returned successfully but left no image.
    #[error("nile sheet wrote no image at {path}")]
    MissingSheet {
        /// The image path the caller asked for.
        path: PathBuf,
    },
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
    /// The candidate cannot be mapped onto the source sequence's audio track.
    #[error(
        "the candidate's audio window cannot be mapped: no containing base clip, no single grouped camera part, or the mic does not share a zero-based session clock"
    )]
    AudioMapping,
    /// The source sequence's audio track has no clip covering the candidate.
    #[error("audio track {track} does not cover the candidate window")]
    AudioCoverage {
        /// 0-based audio track.
        track: usize,
    },
    /// More than one audio track carries material; picking one would be a
    /// guess, so the plan is refused.
    #[error("{tracks} audio tracks carry material; a clip needs one mic track")]
    AudioAmbiguous {
        /// How many audio tracks hold clips.
        tracks: usize,
    },
    /// The sequence has no frame rate yet, so a derive inherits `None` and the
    /// intent's export has no grid to render on. A pasted video clip or an
    /// explicit sequence fps fills it; audio-only material does not.
    #[error("the sequence has no frame rate; paste a video clip or set its fps explicitly")]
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
