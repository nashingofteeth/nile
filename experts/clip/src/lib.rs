//! The clip expert: social-clip selection and applied sequences over nile's
//! protocol.
//!
//! Selection mines a stored transcript with a model (or recorded fixture),
//! normalizes and gates candidates, and writes `selection.json`. `run` plans
//! every selected candidate as a dual-aspect kit intent, applies it directly
//! into derived sequences, and records the prompt-to-sequence mapping; the
//! human reviews the timeline in nile afterward. `--propose-only` stops before
//! apply. The expert never renders: nile owns preview, export and jobs.

#![warn(missing_docs)]

mod audit;
mod certify;
mod inspect;
mod judge;
mod plan;
mod run;
mod select;
mod status;
mod verify;

pub(crate) use judge::{judge_live, review, visual};
pub(crate) use plan::{angles, crop, crop_plan, pins, plan_build, reframe, speakers, subjects};
#[cfg(test)]
pub(crate) use plan::{pins_apply, pins_remove};
pub(crate) use select::{candidate, miner, selection, source, transcript};
mod corrections;
mod error;
mod feedback;
mod frames;
pub mod media;
mod preflight;
mod variety;

pub use audit::{
    AuditReport, EntryExit, Word, audit_file, audit_plan, entry_exit_report, read_words,
};
pub use certify::{CertifyOptions, certify};
pub use corrections::{
    Directive, DirectivesFile, distill_directives, drop_rule_sources, load_directives, merge_rules,
    unresolved_categories,
};
pub use error::Error;
pub use feedback::{
    Category, FeedbackSummary, Note, collect_notes, infer_category, live_annotation_keys,
    retire_removed_cases, set_case_states, sync_cases,
};
pub use frames::{FrameSet, read_frames};
pub use inspect::{Inspection, inspect};
pub use judge::cv::{
    CvAsset, CvReport, CvRequest, CvSheet, CvWindow, cv, default_cv_script, resolve_asset, window,
};
pub use judge::judge_live::JudgeOptions;
pub use judge::review::{
    FixtureReviewer, OpencodeReviewer, ReviewOptions, ReviewReply, ReviewRequest, Reviewed,
    Reviewer, Verdict, review_candidates,
};
pub use judge::visual::{CamScore, PerCam, read_per_cam};
pub use judge::{JudgeReply, JudgeSegment, JudgeSpan, read_judge_reply};
pub use plan::angles::{AngleSpan, plan_angles};
pub use plan::crop::{CropChoice, CropWindow, Face, crop_keys, pick_crop_x};
pub use plan::crop_plan::CropProvenance;
pub use plan::pins::{
    Corrections, Pin, corrections_from_cases, corrections_from_cases_with_words, merge_corrections,
    read_corrections,
};
pub use plan::pins_remove::{drop_case_sources, merge_selected_corrections};
pub use plan::speakers::{
    CONFIDENCE_FLOOR, Side, SpeakerMap, Turn, dominant_side, parse_pins, read_speaker_map,
    read_turns, speaker_side_map,
};
pub use plan::subjects::{
    Seats, Subjects, WorkSample, parse_hands, read_subjects, seats_from_frames,
    subjects_from_frames, work_at,
};
pub use plan::{
    Aspect, ClipPlan, PLAN_SCHEMA, PlanPair, PlanProposal, PlannedAudio, PlannedAudioPart,
    ProposalPair, build_plan, build_plan_aspect, build_plan_with_angles,
    build_plan_with_angles_aspect, build_plan_with_crop, draft_for_plans, plan, plan_judged_angles,
    preflight, preflight_sequence, propose,
};
pub use run::{RunOptions, RunSummary, run};
pub use select::candidate::CropTarget;
pub use select::candidate::{
    Candidate, CandidateSource, SelectOptions, rank_candidates, select_candidate,
};
pub use select::miner::{
    FixtureMiner, MineReply, MineRequest, Miner, ModelTime, OpencodeMiner, RawClip, RawMoment,
};
pub use select::seed::{SeedResult, TranscriptFixture, seed_transcript};
pub use select::selection::{
    Constraints, SELECTION_SCHEMA, SelectedClip, SelectedMoment, Selection, SelectionSource,
    finalize, normalize_candidate,
};
pub use select::source::{candidate_from_selection, candidate_from_selection_at};
pub use select::transcript::{
    Line, Silence, annotate_transcript, annotated, chunk_text, full_quote, quote_coverage,
    quote_coverage_windows, silence_inside, snap_end, snap_start, transcript_lines,
};
pub use select::{DEFAULT_PROMPT, SelectRequest, pick_transcript, select_words};
pub use status::status;
pub use verify::{VerifyFailure, VerifyReport, score_samples};

/// Provenance name nile records: `Agent("clip/<version>")`.
pub const EXPERT_NAME: &str = "clip";
/// Provenance version, from this crate's package version.
pub const EXPERT_VERSION: &str = env!("CARGO_PKG_VERSION");
