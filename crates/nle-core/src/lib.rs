//! nle-core: the pure heart of the editor.
//!
//! Everything in here is *logic* — time math, media metadata, the EDL data
//! model and edit operations. It performs no filesystem, process or network
//! I/O; durable stores and sidecars live in `nle-store`. Keeping it pure means
//! it can be unit-tested exhaustively and instantly.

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
mod flatten;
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
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod time;
pub mod timeline;
mod timemap;
pub mod transcript_edit;

pub use crate::{
    flatten::{FlattenError, FlattenedTimeline, NestedStep, SegmentOrigin, flatten_sequence},
    otio::OtioItem,
    otio_export::{
        LossyFeature, LossyKind, MediaOrigins, OtioExport, OtioExportError, OtioExportOptions,
        export as export_otio, export_with_origins as export_otio_with_origins,
    },
    timemap::{TimeMap, TimeMapError, TimeSpan},
};
pub use action::{
    Action, DEFAULT_TRANSITION_FRAMES, Edge, GapLen, Outcome, ParseDefaults, ParseError, Register,
    RegisterEntry, SpeedPercent, Target, TextLen, TransitionLen, TrimTarget, parse_speed_percent,
    run_action, track_label,
};
pub use analysis::{
    AnalysisError, AnalysisProduct, AnalysisSource, AnalyzerInfo, BoxRect, DetectedBox,
    EmptyAnalysis, FrameBoxes, ProductError, ProductResult, ProductSample, SampleGrid,
    SourceSignature, SubjectKey, Transcript, TranscriptInput, Word,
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
    IntentSequence, IntentState, IntentWork, MAX_EVIDENCE_AUDIO_SUMMARIES, MAX_EVIDENCE_REPORTS,
    MAX_EVIDENCE_STILLS, MAX_REVIEW_NOTE_BYTES, PlayheadAnchor, PlayheadEvidence,
    ReportEvidenceRef, SequenceEvidence, StillRef, TrackEvidence,
};
pub use jobs::{
    BatchId, ExportPreset, JOB_VERSION, JobError, JobExport, JobProgress, JobRecord, JobState,
    Recovery,
};
pub use media::{RawFormat, RawProbe, RawStream};
pub use project::{
    Asset, AudioSettings, AudioSource, CanvasPreset, Fit, InvariantError, LinkId, PresetChoice,
    Project, ProjectDiff, ProjectError, SegmentId, SegmentIdError, Sequence, SequenceCursor,
    SequenceOrigin, TrackNo, VideoSettings,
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
pub use {
    extend::{Armed, CommitKind, clip_span, commit_batch, gap_span, plan_commit, resolve_armed},
    group::{MediaGroup, MediaPart},
};
