//! The clip expert: deterministic social-clip selection over nile's protocol.
//!
//! This is the §10 4a vertical slice, not the clipgen port yet. It reads a
//! stored transcript, picks one contiguous word run deterministically,
//! compiles it into a kit intent (a derived 9:16 sequence, one clip with a
//! crop, and a `cam` expectation), and — only after a human approves the
//! intent through nile's separate gate — applies it, exports the sequence,
//! runs `annotation.check`, and writes a report under `experts/clip/reports/`.
//!
//! There is deliberately **no** approve, skip or reject function here. The
//! kit exposes `apply_intent`, and the server refuses an unapproved intent.

#![warn(missing_docs)]

mod candidate;
mod deliver;
mod error;
mod miner;
mod plan;
mod seed;
mod select;
mod transcript;

pub use candidate::{Candidate, SelectOptions, rank_candidates, select_candidate};
pub use deliver::{
    Delivery, DeliveryReport, REPORT_SCHEMA, apply_approved, deliver, report_path, wait_for_job,
};
pub use error::Error;
pub use miner::{
    FixtureMiner, MineReply, MineRequest, Miner, ModelTime, OpencodeMiner, RawClip, RawMoment,
};
pub use plan::{
    ClipPlan, PLAN_SCHEMA, PlanProposal, build_plan, plan, preflight, preflight_sequence, propose,
};
pub use seed::{SeedResult, TranscriptFixture, seed_transcript};
pub use select::{
    Constraints, DEFAULT_PROMPT, SELECTION_SCHEMA, SelectRequest, SelectedClip, SelectedMoment,
    Selection, finalize, normalize_candidate, pick_transcript, select_words,
};
pub use transcript::{
    Line, Silence, annotate_transcript, annotated, chunk_text, full_quote, silence_inside,
    transcript_lines,
};

/// Provenance name nile records: `Agent("clip/<version>")`.
pub const EXPERT_NAME: &str = "clip";
/// Provenance version, from this crate's package version.
pub const EXPERT_VERSION: &str = env!("CARGO_PKG_VERSION");
