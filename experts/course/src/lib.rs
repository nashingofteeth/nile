//! Read-only course expert: inventory, transcripts, coverage and pickups.
//!
//! The expert is a client of the nile protocol and the shared expert kit. It
//! never edits the timeline and never writes the project; its artifacts live
//! under `experts/course/`. Analysis writes (`analysis.add` and the audio
//! sampler) are nile's analysis state, not project state.

#![warn(missing_docs)]

pub mod audio;
pub mod classify;
pub mod inventory;
pub mod outline;
pub mod report;
pub mod verify;

// Compatibility aliases for the module paths used inside the expert.
pub(crate) use classify::{cv, verdicts, visual};
pub(crate) use inventory::model;
pub(crate) use outline::{excerpts, map, map_run, merge, miner, steps};
#[cfg(test)]
pub(crate) use report::pickups;

mod error;
pub mod nile;
pub mod plan;
pub mod switcher;
pub mod transcript;

pub use audio::audio_scan::{ScannedAudio, scan_mic};
pub use audio::{
    AudioLag, AudioTake, AudioThresholds, AudioVerdict, ClipEvent, ClipVerdict, CoverageAudio,
    InTakeEvent, audio_envelope, audio_verdict, best_audio_lag, clip_events_in_takes, clip_verdict,
    coverage_audio, group_clip_events,
};
pub use classify::cv::{CvOptions, run_cv};
pub use classify::verdicts::{
    RawVerdict, StepClassification, StepCoverage, StepStatus, Verdict, classify_steps,
    sanitize_steps, step_met,
};
pub use classify::visual::{
    Activity, CamScore, EvidenceScore, FaceBox, FrameSample, MOTION_MIN, ScoreOptions,
    VisualVerdict, Window, WindowCandidate, WindowHit, WindowItem, WindowStep, choose_windows,
    score_evidence, window_candidates, window_signature,
};
pub use classify::{
    Clarity, Classification, Delivery, Evidence, Flub, ItemStatus, Signal, Visual, apply_steps,
    apply_visual, classify_all, classify_transcript,
};
pub use error::CourseError;
pub use inventory::model::{
    AudioHealth, AudioStatus, CLIP_PEAK_MILLI, CameraInventory, GroupKey, Inventory, Liveness,
    LivenessSummary, MicInventory, PartInventory, Role, ShootInventory,
};
pub use inventory::{BuildOptions, build_inventory};
pub use nile::{CourseNile, ProtocolNile, resolve_project_root};
pub use outline::excerpts::{
    ExcerptOptions, ExcerptWindow, Excerpts, Hit, TranscriptLine, build_excerpts,
    build_step_prompt, quote_grounded,
};
pub use outline::map::{Chunk, build_map_prompt, chunk_transcript, transcript_line};
pub use outline::map_run::{MapFailure, MapOptions, MapOutcome, run_map};
pub use outline::merge::{
    ChunkRef, MappedHit, MappedSignal, SanitizeStats, best_hit, build_evidence, hit_rank,
    looks_like_direction, merge_hits, merge_signals, near_signals, sanitize_hits, sanitize_signals,
};
pub use outline::miner::{FixtureMiner, MapReply, Miner, OpencodeMiner};
pub use outline::step_run::{StepFailure, StepOptions, StepOutcome, run_steps};
pub use outline::steps::{
    ItemSteps, Need, Step, StepSpec, brief_for, catalog as step_catalog, insert_reason_for,
    report as step_report, scope_for, steps_for,
};
pub use outline::{
    Outline, OutlineItem, catalog, catalog_outline, has_strong_keyword, parse_outline,
};
pub use plan::{PlanArtifacts, coverage, outline, pickups as shoot_pickups, report, run_plan};
pub use report::note::{
    MergedNote, NOTE_BEGIN, NOTE_END, front_matter_end, merge_note, strip_title,
};
pub use report::pickups::{
    Pickup, PickupBuild, PickupEvidence, PickupGroup, PickupItem, PickupTotals, build_pickups,
    pickups_for, setup_for,
};
pub use report::{picture_cell, render_pickup_build, render_pickup_list, status_label, steps_cell};
pub use transcript::{add_transcript, resolve_mic_asset};
pub use verify::verify_run::{
    FrameExtractor, NileFramesExtractor, VerifyEntry, VerifyFailure, VerifyInventory,
    VerifyOptions, VerifyOutcome, run_verify,
};

/// The manifest embedded beside the crate; validated before the CLI starts.
pub fn manifest() -> Result<nle_expert_kit::Manifest, CourseError> {
    let manifest: nle_expert_kit::Manifest =
        serde_json::from_str(include_str!("../expert.json"))
            .map_err(|error| CourseError::json("expert.json", error))?;
    manifest.validate()?;
    Ok(manifest)
}
