//! A builder for the `intent.propose` wire payload.
//!
//! The draft carries only expert-owned fields. Identity (manifest name and
//! version) and the default build revision come from [`ExpertContext`], so a
//! proposal cannot claim to be another expert.
//!
//! [`ExpertContext`]: crate::ExpertContext

use nle_core::{Action, ArtifactRef, IntentExpectation, IntentScope, IntentSequence};
use nle_protocol::Call;
use serde_json::Value;

use crate::manifest::Manifest;

/// A proposal under construction, before [`ExpertContext::propose`] adds the
/// identity and stores it.
///
/// [`ExpertContext::propose`]: crate::ExpertContext::propose
#[derive(Debug, Clone, PartialEq)]
pub struct IntentDraft {
    sequence: u32,
    title: String,
    brief: String,
    scope: IntentScope,
    sequence_plan: Option<IntentSequence>,
    payload: Value,
    actions: Vec<Action>,
    expectations: Vec<IntentExpectation>,
    alternate: Option<nle_core::IntentWork>,
    artifacts: Vec<ArtifactRef>,
    base_revision: u64,
}

impl IntentDraft {
    /// Start a draft for `sequence` (zero only when `sequence_plan` creates
    /// one) with the revision it was built against.
    pub fn new(sequence: u32, title: impl Into<String>, base_revision: u64) -> Self {
        Self {
            sequence,
            title: title.into(),
            brief: String::new(),
            scope: IntentScope::default(),
            sequence_plan: None,
            payload: Value::Null,
            actions: Vec::new(),
            expectations: Vec::new(),
            alternate: None,
            artifacts: Vec::new(),
            base_revision,
        }
    }

    /// Set the human-facing brief.
    pub fn brief(mut self, brief: impl Into<String>) -> Self {
        self.brief = brief.into();
        self
    }

    /// Set the claimed source/timeline ranges.
    pub fn scope(mut self, scope: IntentScope) -> Self {
        self.scope = scope;
        self
    }

    /// Add a sequence create/derive step that runs before the actions.
    pub fn sequence_plan(mut self, plan: IntentSequence) -> Self {
        self.sequence_plan = Some(plan);
        self
    }

    /// Set the opaque expert payload.
    pub fn payload(mut self, payload: Value) -> Self {
        self.payload = payload;
        self
    }

    /// Append one compiled catalog action.
    pub fn action(mut self, action: Action) -> Self {
        self.actions.push(action);
        self
    }

    /// Replace the compiled action list.
    pub fn actions(mut self, actions: impl IntoIterator<Item = Action>) -> Self {
        self.actions = actions.into_iter().collect();
        self
    }

    /// Append one expectation to attach on apply.
    pub fn expectation(mut self, expectation: IntentExpectation) -> Self {
        self.expectations.push(expectation);
        self
    }

    /// Replace the expectation list.
    pub fn expectations(
        mut self,
        expectations: impl IntoIterator<Item = IntentExpectation>,
    ) -> Self {
        self.expectations = expectations.into_iter().collect();
        self
    }

    /// Attach a second piece of typed work, applied with this intent under
    /// the same approval and CAS check.
    pub fn alternate(mut self, work: nle_core::IntentWork) -> Self {
        self.alternate = Some(work);
        self
    }

    /// Append one artifact reference.
    pub fn artifact(mut self, artifact: ArtifactRef) -> Self {
        self.artifacts.push(artifact);
        self
    }

    /// Replace the artifact list.
    pub fn artifacts(mut self, artifacts: impl IntoIterator<Item = ArtifactRef>) -> Self {
        self.artifacts = artifacts.into_iter().collect();
        self
    }

    /// Override the build revision (normally the context's current revision).
    pub fn base_revision(mut self, base_revision: u64) -> Self {
        self.base_revision = base_revision;
        self
    }

    /// The revision this draft was built against.
    pub fn built_at(&self) -> u64 {
        self.base_revision
    }

    /// Fill in identity from `manifest` and build the typed wire call.
    pub(crate) fn into_call(self, manifest: &Manifest) -> Call {
        Call::IntentPropose {
            expert: manifest.name.clone(),
            expert_version: manifest.version.clone(),
            sequence: self.sequence,
            title: self.title,
            brief: self.brief,
            scope: self.scope,
            sequence_plan: self.sequence_plan,
            payload: self.payload,
            actions: self.actions,
            expectations: self.expectations,
            alternate: self.alternate.map(Box::new),
            artifacts: self.artifacts,
            base_revision: self.base_revision,
        }
    }
}
