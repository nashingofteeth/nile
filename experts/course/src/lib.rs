//! Read-only course expert: inventory, transcripts, coverage and pickups.
//!
//! The expert is a client of the nile protocol and the shared expert kit. It
//! never edits the timeline and never writes the project; its artifacts live
//! under `experts/course/`. Analysis writes (`analysis.add` and the audio
//! sampler) are nile's analysis state, not project state.

#![warn(missing_docs)]

pub mod audio;
pub mod audio_scan;
pub mod classify;
pub mod cv;
mod error;
mod excerpts;
pub mod frames;
pub mod inventory;
pub mod map;
pub mod map_run;
pub mod merge;
pub mod miner;
pub mod model;
pub mod nile;
pub mod note;
pub mod outline;
pub mod pickups;
pub mod plan;
pub mod report;
pub mod step_run;
pub mod steps;
pub mod switcher;
pub mod transcript;
pub mod verdicts;
pub mod verify_run;
pub mod visual;

pub use audio::{
    AudioLag, AudioTake, AudioThresholds, AudioVerdict, ClipEvent, ClipVerdict, CoverageAudio,
    InTakeEvent, audio_envelope, audio_verdict, best_audio_lag, clip_events_in_takes, clip_verdict,
    coverage_audio, group_clip_events,
};
pub use audio_scan::{ScannedAudio, scan_mic};
pub use classify::{
    Clarity, Classification, Delivery, Evidence, Flub, ItemStatus, Signal, Visual, apply_steps,
    apply_visual, classify_all, classify_transcript,
};
pub use cv::{CvOptions, run_cv};
pub use error::CourseError;
pub use excerpts::{
    ExcerptOptions, ExcerptWindow, Excerpts, Hit, TranscriptLine, build_excerpts,
    build_step_prompt, quote_grounded,
};
pub use inventory::{BuildOptions, build_inventory};
pub use map::{Chunk, build_map_prompt, chunk_transcript, transcript_line};
pub use map_run::{MapFailure, MapOptions, MapOutcome, run_map};
pub use merge::{
    ChunkRef, MappedHit, MappedSignal, SanitizeStats, best_hit, build_evidence, hit_rank,
    looks_like_direction, merge_hits, merge_signals, near_signals, sanitize_hits, sanitize_signals,
};
pub use miner::{FixtureMiner, MapReply, Miner, OpencodeMiner};
pub use model::{
    AudioHealth, AudioStatus, CameraInventory, GroupKey, Inventory, Liveness, LivenessSummary,
    MicInventory, PartInventory, Role, ShootInventory,
};
pub use nile::{CourseNile, ProtocolNile, resolve_project_root};
pub use note::{MergedNote, NOTE_BEGIN, NOTE_END, front_matter_end, merge_note, strip_title};
pub use outline::{
    Outline, OutlineItem, catalog, catalog_outline, has_strong_keyword, parse_outline,
};
pub use pickups::{
    Pickup, PickupBuild, PickupEvidence, PickupGroup, PickupItem, PickupTotals, build_pickups,
    pickups_for, setup_for,
};
pub use plan::{PlanArtifacts, coverage, outline, pickups as shoot_pickups, report, run_plan};
pub use report::{picture_cell, render_pickup_build, render_pickup_list, status_label, steps_cell};
pub use step_run::{StepFailure, StepOptions, StepOutcome, run_steps};
pub use steps::{
    ItemSteps, Need, Step, StepSpec, brief_for, catalog as step_catalog, insert_reason_for,
    report as step_report, scope_for, steps_for,
};
pub use transcript::{add_transcript, resolve_mic_asset};
pub use verdicts::{
    RawVerdict, StepClassification, StepCoverage, StepStatus, Verdict, classify_steps,
    sanitize_steps, step_met,
};
pub use verify_run::{
    FrameExtractor, NileFramesExtractor, VerifyEntry, VerifyFailure, VerifyInventory,
    VerifyOptions, VerifyOutcome, run_verify,
};
pub use visual::{
    Activity, CamScore, EvidenceScore, FaceBox, FrameSample, MOTION_MIN, ScoreOptions,
    VisualVerdict, Window, WindowCandidate, WindowHit, WindowItem, WindowStep, choose_windows,
    score_evidence, window_candidates, window_signature,
};

/// The manifest embedded beside the crate; validated before the CLI starts.
pub fn manifest() -> Result<nle_expert_kit::Manifest, CourseError> {
    let manifest: nle_expert_kit::Manifest =
        serde_json::from_str(include_str!("../expert.json"))
            .map_err(|error| CourseError::json("expert.json", error))?;
    manifest.validate()?;
    Ok(manifest)
}
