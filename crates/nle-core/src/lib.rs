//! nle-core: the pure heart of the editor.
//!
//! Everything in here is *logic* — time math, media metadata, the EDL
//! data model and edit operations. No files are executed, no processes
//! spawned (the project save/load is I/O but pure-data I/O).
//! Keeping it pure means it can be unit-tested exhaustively and instantly.

#![warn(missing_docs)]

pub mod action;
pub mod analysis;
pub mod annotation;
pub mod atem;
pub mod detect;
pub mod document;
pub mod edit;
pub mod edl;
pub mod expect;
pub mod extend;
mod group;
pub mod intent;
pub mod jobs;
pub mod media;
pub mod otio;
pub mod project;
pub mod provenance;
pub mod report;
pub mod state;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod time;
pub mod timeline;
mod timemap;

pub use action::{
    Action, DEFAULT_TRANSITION_FRAMES, Edge, GapLen, Outcome, ParseDefaults, ParseError, Register,
    RegisterEntry, Target, TransitionLen, TrimTarget, load_register,
    load_register_without_migration, parse_speed_percent, register_path, run_action, save_register,
    track_label,
};
pub use analysis::{
    AnalysisError, AnalysisProduct, AnalysisStores, AnalyzerInfo, BoxRect, DetectedBox, FrameBoxes,
    Freshness, ProductError, ProductResult, ProductSample, ProductStore, SampleGrid,
    SourceSignature, SubjectKey, Transcript, TranscriptInput, TranscriptStore, Word,
};
pub use annotation::{Anchor, Annotation, AnnotationKind, AnnotationStatus, ClipPoint, SourceRef};
pub use detect::{Span, reconstruct};
pub use document::{BatchOutcome, Document, PreviewOutcome};
pub use edit::{
    Atom, Batch, Change, EditError, EditOp, GroupChange, Histories, History, HistoryEntry,
    HistoryEntryState, MediaGroupsChange, absorb_outward, add_effect, add_effect_on,
    add_transition, clamp_project, clamp_project_all, clamp_to_media, delete_clip_by_id,
    delete_ripple, delete_under, extend_edge, extend_gap_end, paste, paste_ripple, purge_stumps,
    set_speed, split, trim_in, trim_in_ripple, trim_out, trim_out_ripple,
};
pub use edl::{EdlDoc, EdlError, EdlEvent};
pub use expect::{
    CheckOutcome, CheckReport, CheckResult, CheckSummary, Expectation, ReportRef, TimeRange,
    evaluate, evaluate_with,
};
pub use extend::{
    Armed, CommitKind, armed_edge, clip_span, commit_batch, gap_span, plan_commit, resolve_armed,
};
pub use group::{MediaGroup, MediaPart};
pub use intent::{
    APPROVAL_VERSION, Approval, ApprovalPolicy, ArtifactRef, INTENT_VERSION, Intent, IntentError,
    IntentExpectation, IntentRange, IntentScope, IntentSequence, IntentState, IntentStore,
    IntentWork, MAX_ACTIONS, MAX_PAYLOAD_BYTES, PolicyEntry,
};
pub use jobs::{
    ExportPreset, JOB_VERSION, JobError, JobExport, JobProgress, JobRecord, JobState, JobStore,
    Recovery,
};
pub use media::{RawFormat, RawProbe, RawStream};
pub use otio::{OtioClip, OtioDoc, OtioError, OtioItem, OtioTrack};
pub use project::{
    Asset, AudioSettings, AudioSource, CanvasPreset, Fit, PresetChoice, Project, ProjectDiff,
    ProjectError, Sequence, SequenceDiff, SequenceOrigin, TrackDiff, VideoSettings,
};
pub use provenance::{Actor, Provenance};
pub use report::{
    FrameLocation, FrameSource, FrameSpan, RenderReport, RenderWindow, SourceSide, frame_edge,
};
pub use time::{
    Seconds, Timecode, format_seconds, frame_of, frame_to_seconds_nearest, frame_to_secs,
    frames_to_seconds, grid_time, half_frame, nominal_fps, parse_rate, parse_signed_time,
    parse_time, parse_timecode, secs_f64, timecode_to_frames,
};
pub use timeline::{
    Clip, Timeline, TimelineError, Track, TrackKind, Transition, TransitionKind, TransitionSource,
};
pub use timemap::{TimeMap, TimeMapError, TimeSpan};
