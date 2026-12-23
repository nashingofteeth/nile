//! Compact `intent.list` rows, beside the full intent record a client reads
//! with `intent.get`.
//!
//! They live outside `call.rs` so the wire catalog's enum stays under the line
//! budget; `Reply::Intents` still carries [`IntentListReply`] and the crate
//! re-exports both names.

use nle_core::{Approval, Intent, IntentState};
use serde::{Deserialize, Serialize};

/// One stored intent as `intent.list` reports it: enough for a human panel
/// to choose a row, with the full record left to `intent.get`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IntentSummary {
    /// The store id, never recycled.
    pub id: u64,
    /// Expert name and version (`clip`, `0.1`).
    pub expert: String,
    /// Expert version, recorded in provenance as `Agent("<name>/<version>")`.
    pub expert_version: String,
    /// Target sequence; zero means a plan creates one.
    pub sequence: u32,
    /// Short human title.
    pub title: String,
    /// The human-facing brief.
    #[serde(default)]
    pub brief: String,
    /// Human reviewer note, when present.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub review_note: String,
    /// Lifecycle state.
    pub state: IntentState,
    /// Approval/skip record.
    pub approval: Approval,
    /// Whether a sequence create/derive runs first.
    #[serde(default)]
    pub sequence_plan: bool,
    /// Compiled action count.
    #[serde(default)]
    pub actions: usize,
    /// Expectation count.
    #[serde(default)]
    pub expectations: usize,
    /// Artifact count.
    #[serde(default)]
    pub artifacts: usize,
    /// The optional second work batch (dual-aspect clips), as counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alternate: Option<IntentWorkSummary>,
    /// The revision the expert built the proposal on.
    pub base_revision: u64,
    /// Creation time (unix milliseconds).
    pub created: u64,
    /// Last transition time (unix milliseconds).
    pub updated: u64,
}

/// Compact counts for the optional second work batch in an intent.
///
/// The payload stays opaque; a panel only needs to know that the approved
/// batch also edits another sequence and how much work it carries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntentWorkSummary {
    /// Target sequence (zero only when `sequence_plan` creates one).
    #[serde(default)]
    pub sequence: u32,
    /// Whether this work creates or derives a sequence first.
    #[serde(default)]
    pub sequence_plan: bool,
    /// Compiled action count.
    #[serde(default)]
    pub actions: usize,
    /// Expectation count.
    #[serde(default)]
    pub expectations: usize,
}

impl From<&Intent> for IntentSummary {
    fn from(intent: &Intent) -> Self {
        Self {
            id: intent.id,
            expert: intent.expert.clone(),
            expert_version: intent.expert_version.clone(),
            sequence: intent.sequence,
            title: intent.title.clone(),
            brief: intent.brief.clone(),
            review_note: intent.review_note.clone(),
            state: intent.state,
            approval: intent.approval.clone(),
            sequence_plan: intent.sequence_plan.is_some(),
            actions: intent.actions.len(),
            expectations: intent.expectations.len(),
            artifacts: intent.artifacts.len(),
            alternate: intent.alternate.as_ref().map(|work| IntentWorkSummary {
                sequence: work.sequence,
                sequence_plan: work.sequence_plan.is_some(),
                actions: work.actions.len(),
                expectations: work.expectations.len(),
            }),
            base_revision: intent.base_revision,
            created: intent.created,
            updated: intent.updated,
        }
    }
}

/// `intent.list` result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IntentListReply {
    /// Every stored intent matching the filter, ascending by id.
    pub intents: Vec<IntentSummary>,
}
