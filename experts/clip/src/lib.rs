//! The clip expert: social-clip selection and delivery over nile's protocol.
//!
//! Selection has two halves. [`select_words`] mines a stored transcript with a model
//! (or a recorded fixture), normalizes and gates the candidates, and writes an
//! unapproved `selection.json`. The deterministic picker still backs
//! `plan`/`propose`: it reads the words, picks one contiguous run, and
//! compiles a kit intent (a derived 9:16 sequence, one clip with a crop, and a
//! `cam` expectation). Only after a human approves the intent through nile's
//! separate gate does delivery apply it, export the sequence, run
//! `annotation.check`, and write a report under `experts/clip/reports/`.
//!
//! There is deliberately **no** approve, skip or reject function here. The
//! kit exposes `apply_intent`, and the server refuses an unapproved intent.

#![warn(missing_docs)]

mod deliver;
mod judge;
mod plan;
mod select;

// Compatibility aliases for the module paths used across the expert.
#[cfg(test)]
pub(crate) use deliver::audit;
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

pub use corrections::{
    Directive, DirectivesFile, distill_directives, drop_rule_sources, load_directives, merge_rules,
    unresolved_categories,
};
pub use deliver::audit::{
    AuditReport, EntryExit, Word, audit_file, audit_plan, entry_exit_report, read_words,
};
pub use deliver::deliverables::{DeliverablesReport, Delivered, deliverables};
pub use deliver::status::status;
pub use deliver::verify::{VerifyFailure, VerifyReport, score_samples};
pub use deliver::{
    Deliveries, Delivery, DeliveryReport, REPORT_SCHEMA, apply_approved, deliver, deliver_all,
    report_path, report_path_for, wait_for_job,
};
pub use error::Error;
pub use feedback::{
    Category, FeedbackSummary, Note, collect_notes, infer_category, live_annotation_keys,
    retire_removed_cases, set_case_states, sync_cases,
};
pub use frames::{FrameSet, read_frames};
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
    build_plan_with_angles_aspect, build_plan_with_crop, plan, plan_judged_angles, preflight,
    preflight_sequence, propose,
};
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
pub use select::source::candidate_from_selection;
pub use select::transcript::{
    Line, Silence, annotate_transcript, annotated, chunk_text, full_quote, quote_coverage,
    quote_coverage_windows, silence_inside, snap_end, snap_start, transcript_lines,
};
pub use select::{DEFAULT_PROMPT, SelectRequest, pick_transcript, select_words};

/// Provenance name nile records: `Agent("clip/<version>")`.
pub const EXPERT_NAME: &str = "clip";
/// Provenance version, from this crate's package version.
pub const EXPERT_VERSION: &str = env!("CARGO_PKG_VERSION");
