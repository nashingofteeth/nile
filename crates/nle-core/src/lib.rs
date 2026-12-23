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
mod otio_export;
pub mod perceive;
pub mod project;
pub mod provenance;
pub mod report;
pub mod state;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod time;
pub mod timeline;
mod timemap;

pub use crate::{
    otio::OtioItem,
    otio_export::{
        LossyFeature, LossyKind, MediaOrigins, OtioExport, OtioExportError, OtioExportOptions,
        export as export_otio, export_with_origins as export_otio_with_origins,
    },
};
pub use action::{
    Action, DEFAULT_TRANSITION_FRAMES, Edge, GapLen, Outcome, ParseDefaults, ParseError, Register,
    RegisterEntry, SpeedPercent, Target, TextLen, TransitionLen, TrimTarget, load_register,
    load_register_without_migration, parse_speed_percent, register_path, run_action, save_register,
    track_label,
};
pub use analysis::{
    AnalysisError, AnalysisProduct, AnalysisStores, AnalyzerInfo, BoxRect, DetectedBox, FrameBoxes,
    ProductError, ProductResult, ProductSample, ProductStore, SampleGrid, SourceSignature,
    SubjectKey, Transcript, TranscriptInput, TranscriptStore, Word,
};
pub use annotation::{Anchor, Annotation, AnnotationKind, AnnotationStatus, ClipPoint, SourceRef};
pub use detect::{Span, reconstruct};
pub use document::{BatchOutcome, Document, PreviewOutcome};
pub use edit::{
    Batch, Change, EditError, Histories, History, HistoryEntry, HistoryEntryState, add_transition,
    clamp_project, clamp_project_all, clamp_to_media, delete_ripple, delete_under, paste,
    paste_ripple, split, trim_in, trim_in_ripple, trim_out, trim_out_ripple,
};
pub use edl::EdlEvent;
pub use expect::{
    CheckOutcome, CheckReport, CheckResult, CheckSummary, Expectation, ReportRef, TimeRange,
    evaluate, evaluate_with,
};
pub use intent::{
    Approval, ApprovalPolicy, ArtifactRef, AudioSnapshot, AudioSummaryRef, CONTACT_SHEET_COLUMNS,
    ContactSheetRef, EvidenceBundle, EvidenceDiff, EvidenceProvenance, EvidenceRefs,
    ExpectationVerdict, Intent, IntentError, IntentExpectation, IntentRange, IntentScope,
    IntentSequence, IntentState, IntentStore, IntentWork, MAX_EVIDENCE_AUDIO_SUMMARIES,
    MAX_EVIDENCE_REPORTS, MAX_EVIDENCE_STILLS, MAX_REVIEW_NOTE_BYTES, PlayheadAnchor,
    PlayheadEvidence, ReportEvidenceRef, SequenceEvidence, StillRef, TrackEvidence,
};
pub use jobs::{
    BatchId, ExportPreset, JOB_VERSION, JobError, JobExport, JobProgress, JobRecord, JobState,
    JobStore, Recovery,
};
pub use media::{RawFormat, RawProbe, RawStream};
pub use project::{
    Asset, AudioSettings, AudioSource, CanvasPreset, Fit, InvariantError, PresetChoice, Project,
    ProjectDiff, ProjectError, SegmentId, SegmentIdError, Sequence, SequenceCursor, SequenceOrigin,
    TrackNo, VideoSettings,
};
pub use provenance::{Actor, Provenance};
pub use report::{FrameLocation, RenderReport, RenderWindow};
pub use time::{
    Seconds, format_seconds, frame_of, frame_to_seconds_nearest, frame_to_secs, frames_to_seconds,
    grid_time, half_frame, parse_rate, parse_signed_time, parse_time, parse_timecode, secs_f64,
    timecode_to_frames,
};
pub use timeline::{
    Clip, Timeline, Track, TrackKind, Transition, TransitionKind, TransitionSource,
};
pub use timemap::{TimeMap, TimeMapError, TimeSpan};
pub use {
    extend::{Armed, CommitKind, clip_span, commit_batch, gap_span, plan_commit, resolve_armed},
    group::{MediaGroup, MediaPart},
};
