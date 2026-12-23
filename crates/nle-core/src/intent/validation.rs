use std::path::Path;

use serde_json::Value;

use crate::annotation::Anchor;
use crate::provenance::Actor;

use super::error::*;
use super::model::*;
use super::store::{approval_path, now_ms, validate_relative, write_atomic};

impl Intent {
    /// Build a proposed intent; the store assigns the id.
    pub fn proposed(
        expert: String,
        expert_version: String,
        actor: Actor,
        sequence: u32,
        title: String,
        base_revision: u64,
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
            approval: Approval::default(),
            review_note: String::new(),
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
        if self.review_note.len() > MAX_REVIEW_NOTE_BYTES {
            return Err(IntentError::Invalid(format!(
                "review note is {} bytes; the limit is {MAX_REVIEW_NOTE_BYTES}",
                self.review_note.len()
            )));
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

    /// Attach or clear a human review note. Does not change the lifecycle
    /// state or touch the project; an empty note clears it.
    pub fn annotate(&mut self, actor: &Actor, note: &str) -> Result<(), IntentError> {
        if !matches!(actor, Actor::Human) {
            return Err(IntentError::Refused(actor.clone(), "annotate"));
        }
        if matches!(self.state, IntentState::Applied) {
            return Err(IntentError::Invalid(
                "cannot annotate an applied intent".into(),
            ));
        }
        let note = note.trim();
        if note.len() > MAX_REVIEW_NOTE_BYTES {
            return Err(IntentError::Invalid(format!(
                "review note is {} bytes; the limit is {MAX_REVIEW_NOTE_BYTES}",
                note.len()
            )));
        }
        self.review_note = note.to_string();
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

    /// Whether `apply` may proceed. Expert runs apply directly by default;
    /// `--propose-only` is a client choice to stop before calling apply.
    pub fn may_apply(&self) -> bool {
        matches!(self.state, IntentState::Proposed | IntentState::Approved)
    }

    /// Mark an intent applied.
    pub fn mark_applied(&mut self) -> Result<(), IntentError> {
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
