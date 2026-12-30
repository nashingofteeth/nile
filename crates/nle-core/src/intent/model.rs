use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::action::Action;
use crate::annotation::Anchor;
use crate::expect::Expectation;
use crate::jobs::ExportPreset;
use crate::project::{AudioSource, CanvasPreset, Fit, VideoSettings};
use crate::provenance::Actor;
use crate::time::Seconds;

/// The only intent-store schema this build reads.
pub const INTENT_VERSION: u32 = 1;
/// The only approval-policy schema this build reads.
pub const APPROVAL_VERSION: u32 = 1;
/// Maximum serialized size of the opaque intent payload.
pub const MAX_PAYLOAD_BYTES: usize = 1024 * 1024;
/// Maximum actions in one intent; a larger batch should be split.
pub const MAX_ACTIONS: usize = 256;
/// Maximum UTF-8 byte length of a human review note.
pub const MAX_REVIEW_NOTE_BYTES: usize = 4096;

/// One proposed edit, from proposal to apply.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Intent {
    /// Store schema, [`INTENT_VERSION`].
    pub version: u32,
    /// Store id, never recycled.
    pub id: u64,
    /// Expert name (`clip`, `course`, …).
    pub expert: String,
    /// Expert version, recorded in provenance as `Agent("<name>/<version>")`.
    pub expert_version: String,
    /// Who proposed it.
    pub actor: Actor,
    /// Target sequence (the one the actions address, or the source of a derive).
    pub sequence: u32,
    /// Short human title.
    pub title: String,
    /// Why the intent exists; the human-facing brief.
    #[serde(default)]
    pub brief: String,
    /// What media/timeline the intent touches.
    #[serde(default)]
    pub scope: IntentScope,
    /// Optional sequence creation/derivation, applied before `actions`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence_plan: Option<IntentSequence>,
    /// Opaque expert JSON, capped by [`MAX_PAYLOAD_BYTES`].
    #[serde(default)]
    pub payload: Value,
    /// Optional compiled proposal, applied as one undo batch.
    #[serde(default)]
    pub actions: Vec<Action>,
    /// Expectations to attach when applied.
    #[serde(default)]
    pub expectations: Vec<IntentExpectation>,
    /// Optional second piece of typed work, applied after the primary batch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alternate: Option<IntentWork>,
    /// Files the expert produced, relative to its workspace.
    #[serde(default)]
    pub artifacts: Vec<ArtifactRef>,
    /// The project revision the proposal was built against.
    pub base_revision: u64,
    /// Lifecycle state.
    pub state: IntentState,
    /// Legacy approval record (kept as data; expert runs apply directly).
    pub approval: Approval,
    /// Human reviewer note; absent on old records and when empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub review_note: String,
    /// Creation time (unix milliseconds).
    pub created: u64,
    /// Last transition time (unix milliseconds).
    pub updated: u64,
}

/// Extra typed work applied by one intent, in the same CAS transaction.
///
/// Dual-aspect clips use this for the second sequence: nile applies one intent
/// directly and creates and edits both deliverables before bumping the
/// revision once more.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IntentWork {
    /// Optional sequence creation/derivation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence_plan: Option<IntentSequence>,
    /// Target sequence (zero only with a create plan).
    pub sequence: u32,
    /// Catalog actions on the active target.
    #[serde(default)]
    pub actions: Vec<Action>,
    /// Expectations to attach.
    #[serde(default)]
    pub expectations: Vec<IntentExpectation>,
    /// Ranges this work claims to touch.
    #[serde(default)]
    pub scope: IntentScope,
    /// Opaque expert JSON for this work.
    #[serde(default)]
    pub payload: Value,
}

/// What a sequence-plan step creates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IntentSequence {
    /// Add an empty sequence.
    Create {
        /// Sequence name.
        name: String,
        /// Frame rate.
        #[serde(
            default,
            with = "crate::time::rational_ser::option",
            skip_serializing_if = "Option::is_none"
        )]
        fps: Option<Seconds>,
        /// Output size.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        video: Option<VideoSettings>,
        /// Named canvas; applied instead of `video` when present.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        canvas: Option<CanvasPreset>,
        /// How the picture meets the canvas.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fit: Option<Fit>,
        /// Default export tier.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        preset: Option<ExportPreset>,
        /// Where the new sequence's sound comes from.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        audio_source: Option<AudioSource>,
    },
    /// Snapshot a sequence into a new one.
    Derive {
        /// Source sequence id.
        from: u32,
        /// New sequence name.
        name: String,
        /// Output size override.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        video: Option<VideoSettings>,
        /// Named canvas override.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        canvas: Option<CanvasPreset>,
        /// Framing override.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fit: Option<Fit>,
        /// Frame-rate override.
        #[serde(
            default,
            with = "crate::time::rational_ser::option",
            skip_serializing_if = "Option::is_none"
        )]
        fps: Option<Seconds>,
        /// Export-tier override.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        preset: Option<ExportPreset>,
        /// Sound-source override.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        audio_source: Option<AudioSource>,
        /// Regenerate even when the copy has manual edits.
        #[serde(default)]
        force: bool,
    },
}

/// Ranges the intent claims to touch. Generic source/timeline only.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct IntentScope {
    /// Declared ranges; empty means "not specified".
    #[serde(default)]
    pub ranges: Vec<IntentRange>,
}

/// One range in an intent's scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "on", rename_all = "snake_case")]
pub enum IntentRange {
    /// A range inside one pooled source.
    Source {
        /// Pooled asset id.
        asset: u32,
        /// Inclusive source start.
        #[serde(with = "crate::time::rational_ser")]
        start: Seconds,
        /// Exclusive source end.
        #[serde(with = "crate::time::rational_ser")]
        end: Seconds,
    },
    /// A range on one sequence.
    Timeline {
        /// Sequence id.
        sequence: u32,
        /// Inclusive timeline start.
        #[serde(with = "crate::time::rational_ser")]
        start: Seconds,
        /// Exclusive timeline end.
        #[serde(with = "crate::time::rational_ser")]
        end: Seconds,
    },
}

/// An expectation and the anchor it should be attached to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IntentExpectation {
    /// Where the annotation lands.
    pub anchor: Anchor,
    /// The typed check.
    pub expect: Expectation,
}

/// A file produced by the expert.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactRef {
    /// Human name.
    pub name: String,
    /// Path relative to the expert workspace.
    pub path: String,
    /// Size in bytes.
    pub bytes: u64,
    /// Stable 64-bit FNV-1a content fingerprint (not a cryptographic digest).
    pub hash: String,
}

/// Intent lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum IntentState {
    /// Still being edited; never applied without becoming proposed.
    #[default]
    Draft,
    /// Proposed and ready for direct apply (or `--propose-only` keep).
    Proposed,
    /// Legacy approval state from optional old approval records.
    Approved,
    /// Applied to the project.
    Applied,
    /// Rejected; terminal.
    Rejected,
    /// Replaced by a newer intent; terminal.
    Superseded,
}

/// Who allowed (or skipped) the intent, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approval {
    /// Whether an approval or skip was recorded (legacy metadata; apply never requires it).
    pub required: bool,
    /// Whether a skip was used instead of an approval.
    pub skipped: bool,
    /// Who approved/skipped; `Human` until then.
    pub by: Actor,
    /// Named policy id, when `by` is `Policy`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<String>,
    /// Human-readable reason.
    #[serde(default)]
    pub reason: String,
    /// When approved/skipped (unix milliseconds; 0 until then).
    #[serde(default)]
    pub at: u64,
}

impl Default for Approval {
    fn default() -> Self {
        Self {
            required: false,
            skipped: false,
            by: Actor::Human,
            policy: None,
            reason: String::new(),
            at: 0,
        }
    }
}

/// A named approval policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalPolicy {
    /// Schema, [`APPROVAL_VERSION`].
    pub version: u32,
    /// Legacy approval policy default; expert runs apply directly.
    #[serde(default = "yes")]
    pub default_required: bool,
    /// Who may skip: `human`, `policy`, or both.
    #[serde(default = "default_skip_by")]
    pub skip_by: Vec<String>,
    /// Named policies.
    #[serde(default)]
    pub policies: Vec<PolicyEntry>,
}

fn yes() -> bool {
    true
}

fn default_skip_by() -> Vec<String> {
    vec!["human".into(), "policy".into()]
}

impl Default for ApprovalPolicy {
    fn default() -> Self {
        Self {
            version: APPROVAL_VERSION,
            default_required: true,
            skip_by: default_skip_by(),
            policies: Vec::new(),
        }
    }
}

/// One named policy an expert may request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyEntry {
    /// Stable id the expert names.
    pub id: String,
    /// Expert the policy applies to.
    pub expert: String,
    /// Why it exists.
    #[serde(default)]
    pub reason: String,
    /// Who created it.
    pub created_by: Actor,
    /// Creation time (unix milliseconds).
    #[serde(default)]
    pub created_at: u64,
}
