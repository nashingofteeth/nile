//! Store tests moved from `nle-core` so the model crate stays filesystem-free.
//!
//! Children reach the shared imports through `use super::*;`.

#![allow(unused_imports)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::prelude::*;
use crate::state;
use crate::{
    AnalysisStores, IntentStore, JobStore, ProductStore, TempSweep, TranscriptStore, load_register,
    load_register_without_migration, output_identity, register_path, save_register,
};

use nle_core::action::{Action, REGISTER_VERSION, Register, RegisterEntry};
use nle_core::analysis::{
    AnalysisError, AnalysisProduct, AnalyzerInfo, AudioWindowLevel, BOX_MIN_SIDE, BoxRect,
    DetectedBox, FrameBoxes, Freshness, MAX_EXTERNAL_PAYLOAD_BYTES, MAX_EXTERNAL_SCHEMA_LEN,
    MAX_SAMPLE_BYTES, PRODUCT_VERSION, ProductError, ProductKind, ProductResult, ProductSample,
    ProductSummary, SAMPLE_VERSION, SampleGrid, SourceSignature, SubjectKey, TRANSCRIPT_VERSION,
    Transcript, TranscriptInput, TranscriptSummary, Word, is_product_hash, is_transcript_hash,
    samples_in, sort_detected_boxes,
};
use nle_core::annotation::{Anchor, Annotation, AnnotationKind, ClipPoint, SourceRef};
use nle_core::edit::{
    self, Actor, EditError, HISTORY_VERSION, Histories, HistoriesState, History, HistoryEntry,
    HistoryState, split, split_on, trim_in, trim_out,
};
use nle_core::expect::Expectation;
use nle_core::intent::{
    APPROVAL_VERSION, ApprovalPolicy, ArtifactRef, Intent, IntentError, IntentState, IntentWork,
    MAX_ACTIONS, MAX_PAYLOAD_BYTES, MAX_REVIEW_NOTE_BYTES, PolicyEntry,
};
use nle_core::jobs::{
    BatchId, DAY_SECS, ExportPreset, JOB_FILE, JOB_VERSION, JobError, JobExport, JobProgress,
    JobRecord, JobState, SNAPSHOT_FILE, copy_path, now_secs, partial_path, prune_plan,
    prune_plan_in_batch,
};
use nle_core::project::{
    Asset, AudioSettings, AudioSource, CanvasPreset, Fit, PROJECT_VERSION, Project, ProjectError,
    SegmentId, Sequence, SequenceCursor, TrackNo, VideoSettings,
};
use nle_core::provenance::Provenance;
use nle_core::report::{
    FrameLocation, FrameSource, REPORT_VERSION, RenderReport, RenderWindow, ReportError, SourceSide,
};
use nle_core::testing::{
    Probe, TestProject, clip, gap, probe_report, probe_video, without_revision,
};
use nle_core::time::{Seconds, secs_f64};
use nle_core::timeline::{
    AdjustmentSegment, Clip, Effect, Gap, Rgb, Segment, Track, TrackKind, Transition,
    TransitionKind, TransitionSource,
};
use nle_core::{AudioSnapshot, CheckResult, Document, RawProbe, SourceRef as AnnotationSourceRef};

mod analysis;
mod document_adoption;
mod document_persist;
mod document_persist_clamp;
mod history_sidecar;
mod intent;
mod jobs;
mod project_io;
mod register;
mod report;

fn s(n: i64) -> Seconds {
    Seconds::from_integer(n)
}

fn probe(duration: &str) -> RawProbe {
    probe_video(duration)
}

fn document() -> Document {
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let (asset, _) = p
        .add_asset("/media/red.mp4".into(), probe("4"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 1,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(2),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })];
    Document::new(p)
}

fn second_sequence(doc: &mut Document) -> u32 {
    let id = doc
        .project_mut()
        .add_sequence("Second", Some(Seconds::new(30, 1)), None)
        .unwrap();
    doc.select_sequence(id).unwrap();
    doc.project_mut()
        .timeline
        .video_track_mut()
        .unwrap()
        .segments = vec![Segment::Clip(Clip {
        id: 2,
        asset: 1,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(2),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })];
    id
}

fn fixture() -> Project {
    let mut p = TestProject::new();
    let a = p.add_media_secs("/media/red.mp4", "10");
    p.project_mut().timeline.video_track_mut().unwrap().segments =
        vec![clip(1, a, 1, 3), gap(1), clip(2, a, 0, 2)];
    p.into_project()
}

fn clip_ids(p: &Project) -> Vec<u32> {
    p.timeline
        .video_track()
        .unwrap()
        .segments
        .iter()
        .filter_map(|s| match s {
            Segment::Clip(c) => Some(c.id),
            Segment::Gap(_)
            | Segment::Transition(_)
            | Segment::Text(_)
            | Segment::Adjustment(_)
            | Segment::Sequence(_) => None,
        })
        .collect()
}
