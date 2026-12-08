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

mod angles;
mod audit;
mod backstops;
mod candidate;
mod corrections;
mod crop;
mod crop_plan;
mod cv;
mod deliver;
mod deliverables;
mod error;
mod feedback;
mod frames;
mod judge;
mod judge_live;
pub mod media;
mod miner;
mod pins;
mod pins_apply;
mod pins_remove;
mod plan;
mod plan_build;
mod preflight;
mod review;
mod seed;
mod select;
mod selection;
mod source;
mod speakers;
mod status;
mod subjects;
mod transcript;
mod variety;
mod verify;
mod visual;

pub use angles::{AngleSpan, plan_angles};
pub use audit::{
    AuditReport, EntryExit, Word, audit_file, audit_plan, entry_exit_report, read_words,
};
pub use candidate::CropTarget;
pub use candidate::{Candidate, CandidateSource, SelectOptions, rank_candidates, select_candidate};
pub use corrections::{
    Directive, DirectivesFile, distill_directives, drop_rule_sources, load_directives, merge_rules,
    unresolved_categories,
};
pub use crop::{CropChoice, CropWindow, Face, crop_keys, pick_crop_x};
pub use crop_plan::CropProvenance;
pub use cv::{
    CvAsset, CvReport, CvRequest, CvSheet, CvWindow, cv, default_cv_script, resolve_asset, window,
};
pub use deliver::{
    Deliveries, Delivery, DeliveryReport, REPORT_SCHEMA, apply_approved, deliver, deliver_all,
    report_path, report_path_for, wait_for_job,
};
pub use deliverables::{DeliverablesReport, Delivered, deliverables};
pub use error::Error;
pub use feedback::{
    Category, FeedbackSummary, Note, collect_notes, infer_category, live_annotation_keys,
    retire_removed_cases, set_case_states, sync_cases,
};
pub use frames::{FrameSet, read_frames};
pub use judge::{JudgeReply, JudgeSegment, JudgeSpan, read_judge_reply};
pub use judge_live::JudgeOptions;
pub use miner::{
    FixtureMiner, MineReply, MineRequest, Miner, ModelTime, OpencodeMiner, RawClip, RawMoment,
};
pub use pins::{Corrections, Pin, corrections_from_cases, merge_corrections, read_corrections};
pub use pins_remove::{drop_case_sources, merge_selected_corrections};
pub use plan::{
    Aspect, ClipPlan, PLAN_SCHEMA, PlanPair, PlanProposal, PlannedAudio, PlannedAudioPart,
    ProposalPair, build_plan, build_plan_aspect, build_plan_with_angles,
    build_plan_with_angles_aspect, build_plan_with_crop, plan, plan_judged_angles, preflight,
    preflight_sequence, propose,
};
pub use review::{
    FixtureReviewer, OpencodeReviewer, ReviewOptions, ReviewReply, ReviewRequest, Reviewed,
    Reviewer, Verdict, review_candidates,
};
pub use seed::{SeedResult, TranscriptFixture, seed_transcript};
pub use select::{DEFAULT_PROMPT, SelectRequest, pick_transcript, select_words};
pub use selection::{
    Constraints, SELECTION_SCHEMA, SelectedClip, SelectedMoment, Selection, SelectionSource,
    finalize, normalize_candidate,
};
pub use source::candidate_from_selection;
pub use speakers::{
    CONFIDENCE_FLOOR, Side, SpeakerMap, Turn, dominant_side, parse_pins, read_turns,
    speaker_side_map,
};
pub use status::status;
pub use subjects::{
    Seats, Subjects, WorkSample, parse_hands, read_subjects, seats_from_frames,
    subjects_from_frames, work_at,
};
pub use transcript::{
    Line, Silence, annotate_transcript, annotated, chunk_text, full_quote, quote_coverage,
    quote_coverage_windows, silence_inside, snap_end, snap_start, transcript_lines,
};
pub use verify::{VerifyFailure, VerifyReport, score_samples};
pub use visual::{CamScore, PerCam, read_per_cam};

/// Provenance name nile records: `Agent("clip/<version>")`.
pub const EXPERT_NAME: &str = "clip";
/// Provenance version, from this crate's package version.
pub const EXPERT_VERSION: &str = env!("CARGO_PKG_VERSION");
