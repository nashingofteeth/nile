//! Intents: an expert's proposed edit, waiting for human approval.
//!
//! Intents are nile state beside the project (`.nile/<project-id>/intents/`), not
//! project state: proposing, approving or rejecting never bumps the project
//! revision or history. Applying one is the only project write, and it is one
//! CAS/undo batch.
//!
//! nile treats the payload as opaque expert JSON. The typed parts are generic:
//! an optional `IntentSequence` (create/derive), catalog `Action`s and timeline
//! expectations. No clip/course concepts live here.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::action::Action;
use crate::annotation::Anchor;
use crate::expect::Expectation;
use crate::jobs::ExportPreset;
use crate::project::{AudioSource, Fit};
use crate::project::{CanvasPreset, VideoSettings};
use crate::provenance::Actor;
use crate::state::state_dir;
use crate::time::Seconds;

/// The only intent-store schema this build reads.
pub const INTENT_VERSION: u32 = 1;
/// The only approval-policy schema this build reads.
pub const APPROVAL_VERSION: u32 = 1;
/// Maximum serialized size of the opaque intent payload.
pub const MAX_PAYLOAD_BYTES: usize = 1024 * 1024;
/// Maximum actions in one intent; a larger batch should be split.
pub const MAX_ACTIONS: usize = 256;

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
    /// Approval/skip record.
    pub approval: Approval,
    /// Creation time (unix milliseconds).
    pub created: u64,
    /// Last transition time (unix milliseconds).
    pub updated: u64,
}

/// Extra typed work applied by one intent, in the same CAS transaction.
///
/// Dual-aspect clips use this for the second sequence: the human approves one
/// intent, and nile creates and edits both deliverables before bumping the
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
    /// Waiting for approval.
    Proposed,
    /// Approved by a human.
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
    /// Whether the policy requires approval/skip before apply.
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
            required: true,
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
    /// Whether a fresh intent requires approval by default.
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

/// Why an intent operation was refused.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum IntentError {
    /// The store could not be read/written.
    #[error("intent store: {0}")]
    Io(String),
    /// A stored file is not valid JSON.
    #[error("intent {0}: {1}")]
    Json(u64, String),
    /// A field or transition is invalid.
    #[error("{0}")]
    Invalid(String),
    /// The id is not in the store.
    #[error("intent #{0} not found")]
    NotFound(u64),
    /// The actor may not perform this transition.
    #[error("actor {0:?} may not {1}")]
    Refused(Actor, &'static str),
}

impl Intent {
    /// Build a proposed intent; the store assigns the id.
    pub fn proposed(
        expert: String,
        expert_version: String,
        actor: Actor,
        sequence: u32,
        title: String,
        base_revision: u64,
        required: bool,
    ) -> Self {
        let now = now_ms();
        Self {
            version: INTENT_VERSION,
            id: 0,
            expert,
            expert_version,
            actor,
            sequence,
            title,
            brief: String::new(),
            scope: IntentScope::default(),
            sequence_plan: None,
            payload: Value::Null,
            actions: Vec::new(),
            expectations: Vec::new(),
            alternate: None,
            artifacts: Vec::new(),
            base_revision,
            state: IntentState::Proposed,
            approval: Approval {
                required,
                ..Approval::default()
            },
            created: now,
            updated: now,
        }
    }

    /// Validate the fields that do not need a project.
    pub fn validate(&self) -> Result<(), IntentError> {
        if self.version != INTENT_VERSION {
            return Err(IntentError::Invalid(format!(
                "unsupported intent version {} (expected {INTENT_VERSION})",
                self.version
            )));
        }
        if self.expert.trim().is_empty() || self.expert_version.trim().is_empty() {
            return Err(IntentError::Invalid(
                "expert and expert_version must be non-empty".into(),
            ));
        }
        if self.title.trim().is_empty() {
            return Err(IntentError::Invalid("title is empty".into()));
        }
        if self.sequence == 0 && self.sequence_plan.is_none() {
            return Err(IntentError::Invalid(
                "sequence must be non-zero unless sequence_plan creates one".into(),
            ));
        }
        if self.actions.len() > MAX_ACTIONS {
            return Err(IntentError::Invalid(format!(
                "{} actions; the limit is {MAX_ACTIONS}",
                self.actions.len()
            )));
        }
        if let Some(work) = &self.alternate {
            if work.sequence == 0 && work.sequence_plan.is_none() {
                return Err(IntentError::Invalid(
                    "alternate sequence must be non-zero unless its plan creates one".into(),
                ));
            }
            if work.actions.len() > MAX_ACTIONS {
                return Err(IntentError::Invalid(format!(
                    "{} alternate actions; the limit is {MAX_ACTIONS}",
                    work.actions.len()
                )));
            }
            let payload = serde_json::to_vec(&work.payload).map_err(|error| {
                IntentError::Invalid(format!("alternate payload is not JSON: {error}"))
            })?;
            if payload.len() > MAX_PAYLOAD_BYTES {
                return Err(IntentError::Invalid(format!(
                    "alternate payload is {} bytes; the limit is {MAX_PAYLOAD_BYTES}",
                    payload.len()
                )));
            }
        }
        let payload = serde_json::to_vec(&self.payload)
            .map_err(|error| IntentError::Invalid(format!("payload: {error}")))?;
        if payload.len() > MAX_PAYLOAD_BYTES {
            return Err(IntentError::Invalid(format!(
                "payload is {} bytes; the limit is {MAX_PAYLOAD_BYTES}",
                payload.len()
            )));
        }
        for artifact in &self.artifacts {
            validate_relative(&artifact.path)?;
        }
        let expectations = self
            .expectations
            .iter()
            .chain(self.alternate.iter().flat_map(|work| &work.expectations));
        for expectation in expectations {
            if !matches!(expectation.anchor, Anchor::Timeline { .. }) {
                return Err(IntentError::Invalid(
                    "expectations must be anchored to a timeline range".into(),
                ));
            }
        }
        Ok(())
    }

    /// Whether `actor` may approve this intent. Only a human may.
    pub fn approve(&mut self, actor: &Actor) -> Result<(), IntentError> {
        if !matches!(actor, Actor::Human) {
            return Err(IntentError::Refused(actor.clone(), "approve"));
        }
        if !matches!(self.state, IntentState::Proposed) {
            return Err(IntentError::Invalid(format!(
                "cannot approve an intent in state {:?}",
                self.state
            )));
        }
        self.state = IntentState::Approved;
        self.approval.required = true;
        self.approval.skipped = false;
        self.approval.by = actor.clone();
        self.approval.policy = None;
        self.approval.reason.clear();
        self.approval.at = now_ms();
        self.updated = now_ms();
        Ok(())
    }

    /// Skip approval under the policy. A human may always skip when the
    /// policy allows it; a policy actor must name a matching entry.
    pub fn skip(
        &mut self,
        actor: &Actor,
        policy: &ApprovalPolicy,
        policy_id: Option<&str>,
        reason: &str,
    ) -> Result<(), IntentError> {
        if !matches!(self.state, IntentState::Proposed) {
            return Err(IntentError::Invalid(format!(
                "cannot skip an intent in state {:?}",
                self.state
            )));
        }
        policy.validate()?;
        match actor {
            Actor::Human if policy.skip_by.iter().any(|who| who == "human") => {}
            Actor::Policy(id) if policy.skip_by.iter().any(|who| who == "policy") => {
                let wanted = policy_id.unwrap_or(id.as_str());
                if wanted != id {
                    return Err(IntentError::Refused(
                        actor.clone(),
                        "skip under a different policy",
                    ));
                }
                let entry = policy
                    .policies
                    .iter()
                    .find(|entry| entry.id == wanted)
                    .ok_or_else(|| {
                        IntentError::Invalid(format!("policy {wanted:?} is not configured"))
                    })?;
                if entry.expert != self.expert {
                    return Err(IntentError::Invalid(format!(
                        "policy {wanted:?} is for expert {:?}, not {:?}",
                        entry.expert, self.expert
                    )));
                }
            }
            _ => return Err(IntentError::Refused(actor.clone(), "skip")),
        }
        self.state = IntentState::Approved;
        self.approval.required = true;
        self.approval.skipped = true;
        self.approval.by = actor.clone();
        self.approval.policy = policy_id.map(str::to_string).or_else(|| match actor {
            Actor::Policy(id) => Some(id.clone()),
            _ => None,
        });
        self.approval.reason = reason.to_string();
        self.approval.at = now_ms();
        self.updated = now_ms();
        Ok(())
    }

    /// Reject the intent; a human only.
    pub fn reject(&mut self, actor: &Actor, reason: &str) -> Result<(), IntentError> {
        if !matches!(actor, Actor::Human) {
            return Err(IntentError::Refused(actor.clone(), "reject"));
        }
        if matches!(self.state, IntentState::Applied | IntentState::Rejected) {
            return Err(IntentError::Invalid(format!(
                "cannot reject an intent in state {:?}",
                self.state
            )));
        }
        self.state = IntentState::Rejected;
        self.approval.reason = reason.to_string();
        self.updated = now_ms();
        Ok(())
    }

    /// Whether `apply` may proceed under the approval rules.
    pub fn may_apply(&self) -> bool {
        !self.approval.required || self.approval.skipped || self.state == IntentState::Approved
    }

    /// Mark an approved intent applied.
    pub fn mark_applied(&mut self) -> Result<(), IntentError> {
        if !self.may_apply() {
            return Err(IntentError::Invalid(
                "intent still requires approval or a policy skip".into(),
            ));
        }
        if !matches!(self.state, IntentState::Approved | IntentState::Proposed) {
            return Err(IntentError::Invalid(format!(
                "cannot apply an intent in state {:?}",
                self.state
            )));
        }
        self.state = IntentState::Applied;
        self.updated = now_ms();
        Ok(())
    }
}

impl ApprovalPolicy {
    /// Read the policy beside a project, or the default when absent.
    pub fn load(project_path: &Path) -> Result<Self, IntentError> {
        let path = approval_path(project_path);
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let policy: Self = serde_json::from_str(&text)
                    .map_err(|error| IntentError::Json(0, format!("approval: {error}")))?;
                policy.validate()?;
                Ok(policy)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(IntentError::Io(error.to_string())),
        }
    }

    /// Validate the schema and actor lists.
    pub fn validate(&self) -> Result<(), IntentError> {
        if self.version != APPROVAL_VERSION {
            return Err(IntentError::Invalid(format!(
                "unsupported approval version {} (expected {APPROVAL_VERSION})",
                self.version
            )));
        }
        for who in &self.skip_by {
            if who != "human" && who != "policy" {
                return Err(IntentError::Invalid(format!(
                    "skip_by has unknown actor {who:?}"
                )));
            }
        }
        for entry in &self.policies {
            if entry.id.trim().is_empty() || entry.expert.trim().is_empty() {
                return Err(IntentError::Invalid(
                    "a policy needs a non-empty id and expert".into(),
                ));
            }
        }
        Ok(())
    }

    /// Write the policy atomically.
    pub fn save(&self, project_path: &Path) -> Result<(), IntentError> {
        self.validate()?;
        let path = approval_path(project_path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| IntentError::Io(e.to_string()))?;
        }
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|e| IntentError::Invalid(format!("approval: {e}")))?;
        write_atomic(&path, &bytes)
    }
}

/// The intent store under `.nile/<project-id>/intents/`.
#[derive(Debug, Clone)]
pub struct IntentStore {
    dir: PathBuf,
}

impl IntentStore {
    /// The store beside `project_path`.
    pub fn at(project_path: &Path) -> Self {
        Self {
            dir: state_dir(project_path).join("intents"),
        }
    }

    /// The store directory (created on first write).
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Load every `*.json` intent, ascending by id. Foreign/corrupt files are
    /// an error: this is state, not a cache.
    pub fn list(&self) -> Result<Vec<Intent>, IntentError> {
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(IntentError::Io(error.to_string())),
        };
        let mut intents = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| IntentError::Io(e.to_string()))?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let Some(id) = name.strip_suffix(".json").and_then(|s| s.parse().ok()) else {
                continue;
            };
            intents.push(self.get(id)?);
        }
        intents.sort_by_key(|intent| intent.id);
        Ok(intents)
    }

    /// Load one intent by id.
    pub fn get(&self, id: u64) -> Result<Intent, IntentError> {
        let path = self.dir.join(format!("{id}.json"));
        let text = std::fs::read_to_string(&path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                IntentError::NotFound(id)
            } else {
                IntentError::Io(error.to_string())
            }
        })?;
        let intent: Intent = serde_json::from_str(&text)
            .map_err(|error| IntentError::Json(id, error.to_string()))?;
        intent.validate()?;
        if intent.id != id {
            return Err(IntentError::Json(
                id,
                format!("file names #{id} but the body has #{}", intent.id),
            ));
        }
        Ok(intent)
    }

    /// Store a newly proposed intent, assigning its id.
    pub fn create(&self, mut intent: Intent) -> Result<Intent, IntentError> {
        if intent.id != 0 {
            return Err(IntentError::Invalid(
                "a new intent must not carry an id".into(),
            ));
        }
        let id = self.allocate()?;
        intent.id = id;
        intent.created = now_ms();
        intent.updated = intent.created;
        intent.validate()?;
        self.save(&intent)?;
        Ok(intent)
    }

    /// Atomically write an existing intent.
    pub fn save(&self, intent: &Intent) -> Result<(), IntentError> {
        intent.validate()?;
        if intent.id == 0 {
            return Err(IntentError::Invalid("intent has no id".into()));
        }
        std::fs::create_dir_all(&self.dir).map_err(|e| IntentError::Io(e.to_string()))?;
        let bytes = serde_json::to_vec_pretty(intent)
            .map_err(|e| IntentError::Invalid(format!("intent: {e}")))?;
        write_atomic(&self.dir.join(format!("{}.json", intent.id)), &bytes)
    }

    /// Allocate the next id from `.next-id`, never recycling.
    fn allocate(&self) -> Result<u64, IntentError> {
        std::fs::create_dir_all(&self.dir).map_err(|e| IntentError::Io(e.to_string()))?;
        let path = self.dir.join(".next-id");
        let current = match std::fs::read_to_string(&path) {
            Ok(text) => text.trim().parse::<u64>().unwrap_or(1).max(1),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.highest_existing()? + 1
            }
            Err(error) => return Err(IntentError::Io(error.to_string())),
        };
        let next = current
            .checked_add(1)
            .ok_or_else(|| IntentError::Invalid("intent id space exhausted".into()))?;
        write_atomic(&path, next.to_string().as_bytes())?;
        Ok(current)
    }

    fn highest_existing(&self) -> Result<u64, IntentError> {
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(IntentError::Io(error.to_string())),
        };
        let mut max = 0;
        for entry in entries.flatten() {
            let name = entry.file_name();
            if let Some(id) = name
                .to_str()
                .and_then(|name| name.strip_suffix(".json"))
                .and_then(|s| s.parse::<u64>().ok())
            {
                max = max.max(id);
            }
        }
        Ok(max)
    }
}

fn approval_path(project_path: &Path) -> PathBuf {
    state_dir(project_path).join("approval.json")
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), IntentError> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(dir).map_err(|e| IntentError::Io(e.to_string()))?;
    let tmp = dir.join(format!(
        ".{}.tmp-{}",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("intent"),
        std::process::id()
    ));
    std::fs::write(&tmp, bytes).map_err(|e| IntentError::Io(e.to_string()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        IntentError::Io(e.to_string())
    })
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn validate_relative(path: &str) -> Result<(), IntentError> {
    let path = Path::new(path);
    if path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(IntentError::Invalid(format!(
            "artifact path {path:?} must stay relative and inside the expert workspace"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("nile.json"), b"{}").unwrap();
        dir
    }

    fn proposed() -> Intent {
        Intent::proposed(
            "clip".into(),
            "0.1".into(),
            Actor::Agent("clip/0.1".into()),
            1,
            "Cut the opener".into(),
            7,
            true,
        )
    }

    #[test]
    fn store_assigns_monotonic_ids_and_round_trips() {
        let dir = project();
        let store = IntentStore::at(&dir.path().join("nile.json"));
        let first = store.create(proposed()).unwrap();
        let second = store.create(proposed()).unwrap();
        assert_eq!((first.id, second.id), (1, 2));
        assert_eq!(store.get(1).unwrap().title, "Cut the opener");
        assert_eq!(store.get(2).unwrap().id, 2);
        assert_eq!(store.list().unwrap().len(), 2);
    }

    #[test]
    fn payload_and_action_limits_are_refused() {
        let dir = project();
        let store = IntentStore::at(&dir.path().join("nile.json"));
        let mut intent = proposed();
        intent.payload = Value::String("x".repeat(MAX_PAYLOAD_BYTES + 1));
        assert!(store.create(intent).is_err());

        let mut intent = proposed();
        intent.actions = vec![Action::Undo; MAX_ACTIONS + 1];
        assert!(store.create(intent).is_err());
    }

    #[test]
    fn approval_is_human_only_and_apply_needs_it() {
        let mut intent = proposed();
        assert!(intent.approve(&Actor::Agent("clip/0.1".into())).is_err());
        assert!(!intent.may_apply());
        intent.approve(&Actor::Human).unwrap();
        assert!(intent.may_apply());
        intent.mark_applied().unwrap();
        assert_eq!(intent.state, IntentState::Applied);
    }

    #[test]
    fn skip_requires_the_policy_to_match() {
        let policy = ApprovalPolicy {
            policies: vec![PolicyEntry {
                id: "nightly".into(),
                expert: "course".into(),
                reason: "read-only".into(),
                created_by: Actor::Human,
                created_at: 0,
            }],
            ..ApprovalPolicy::default()
        };
        let mut intent = proposed();
        intent.expert = "course".into();
        // Agent can never skip.
        assert!(
            intent
                .skip(
                    &Actor::Agent("course/0.1".into()),
                    &policy,
                    None,
                    "trust me"
                )
                .is_err()
        );
        // A policy id must exist and match the expert.
        assert!(
            intent
                .skip(&Actor::Policy("nightly".into()), &policy, None, "night")
                .is_ok()
        );
        let mut other = proposed();
        other.expert = "clip".into();
        assert!(
            other
                .skip(&Actor::Policy("nightly".into()), &policy, None, "night")
                .is_err()
        );
        // A human may skip.
        let mut human = proposed();
        human
            .skip(&Actor::Human, &policy, None, "reviewed")
            .unwrap();
        assert!(human.may_apply());
    }

    #[test]
    fn expectations_must_be_timeline_anchored() {
        let mut intent = proposed();
        intent.expectations = vec![IntentExpectation {
            anchor: Anchor::Source {
                source: crate::annotation::SourceRef::Asset { id: 1 },
                time: Seconds::from_integer(0),
            },
            expect: Expectation::NoSliver {
                min_frames: 1,
                asset: None,
            },
        }];
        assert!(intent.validate().is_err());
        intent.expectations.clear();
        intent.alternate = Some(IntentWork {
            sequence_plan: None,
            sequence: 1,
            actions: Vec::new(),
            expectations: vec![IntentExpectation {
                anchor: Anchor::Source {
                    source: crate::annotation::SourceRef::Asset { id: 1 },
                    time: Seconds::from_integer(0),
                },
                expect: Expectation::NoSliver {
                    min_frames: 1,
                    asset: None,
                },
            }],
            scope: IntentScope::default(),
            payload: serde_json::Value::Null,
        });
        assert!(
            intent.validate().is_err(),
            "the alternate's expectations are validated too"
        );
    }

    #[test]
    fn artifact_paths_cannot_escape() {
        let mut intent = proposed();
        intent.artifacts = vec![ArtifactRef {
            name: "report".into(),
            path: "../outside.json".into(),
            bytes: 1,
            hash: "0".into(),
        }];
        assert!(intent.validate().is_err());
    }
}
