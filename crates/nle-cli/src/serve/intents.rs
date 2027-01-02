//! `intent.*` over the wire: the store beside the project, with apply as the
//! only project write.
//!
//! Propose constructs the provenance actor (`Agent("<expert>/<version>")`).
//! List/get/approve/skip/reject touch only the store; apply CAS-checks the
//! live revision and both the request token and the proposal's own baseline,
//! runs the sequence plan and the action+expectation batch, saves, emits
//! events, and only then marks the intent applied. A proposed intent may be
//! applied directly; `--propose-only` is a caller choice to stop before apply.

use nle_core::{Actor, ApprovalPolicy, Intent, IntentError, IntentState, secs_f64};
use nle_protocol::{Event, IntentApplied, IntentListReply, IntentSummary, Reply, RpcError};
use nle_store::IntentStore;
use nle_store::prelude::*;

use crate::session::playhead;

use super::ServeHandler;

impl ServeHandler {
    fn intent_store(&self) -> IntentStore {
        IntentStore::at(self.session.path())
    }

    pub(super) fn intent_list(&self, sequence: Option<u32>) -> Result<Reply, RpcError> {
        let intents = self
            .intent_store()
            .list()
            .map_err(intent_rpc)?
            .iter()
            .filter(|intent| sequence.is_none_or(|id| intent.sequence == id))
            .map(IntentSummary::from)
            .collect();
        Ok(Reply::Intents(IntentListReply { intents }))
    }

    pub(super) fn intent_get(&self, id: u64) -> Result<Reply, RpcError> {
        Ok(Reply::Intent(
            self.intent_store().get(id).map_err(intent_rpc)?,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn intent_propose(
        &mut self,
        expert: &str,
        expert_version: &str,
        sequence: u32,
        title: &str,
        brief: &str,
        scope: nle_core::IntentScope,
        sequence_plan: Option<nle_core::IntentSequence>,
        payload: serde_json::Value,
        actions: Vec<nle_core::Action>,
        expectations: Vec<nle_core::IntentExpectation>,
        alternate: Option<nle_core::IntentWork>,
        artifacts: Vec<nle_core::ArtifactRef>,
        base_revision: u64,
    ) -> Result<Reply, RpcError> {
        if sequence != 0 && self.session.project().sequence(sequence).is_none() {
            return Err(RpcError::invalid_params(format!(
                "sequence #{sequence} not found"
            )));
        }
        let actor = Actor::Agent(format!("{expert}/{expert_version}"));
        let mut intent = Intent::proposed(
            expert.to_string(),
            expert_version.to_string(),
            actor,
            sequence,
            title.to_string(),
            base_revision,
        );
        intent.brief = brief.to_string();
        intent.scope = scope;
        intent.sequence_plan = sequence_plan;
        intent.payload = payload;
        intent.actions = actions;
        intent.expectations = expectations;
        intent.alternate = alternate;
        intent.artifacts = artifacts;
        let stored = self.intent_store().create(intent).map_err(intent_rpc)?;
        Ok(Reply::Intent(stored))
    }

    pub(super) fn intent_preview(&mut self, id: u64) -> Result<Reply, RpcError> {
        let intent = self.intent_store().get(id).map_err(intent_rpc)?;
        let live = self.session.revision();
        if intent.base_revision != live {
            return Err(RpcError::revision_conflict_for(
                id,
                intent.base_revision,
                live,
            ));
        }
        let actions: Vec<&nle_core::Action> = intent_actions(&intent).collect();
        self.check_register_actions(actions.iter().copied())?;
        let anchor = self.session.project().playhead;
        let preview = self.session.preview_intent(id).map_err(session_rpc)?;
        let playhead = match preview
            .evidence
            .as_ref()
            .and_then(|evidence| evidence.diff.playhead.explicit)
        {
            Some(at) => Some(at),
            None => preview
                .outcome
                .playhead
                .map(|frame| self.frame_seconds(frame))
                .transpose()?,
        };
        let evidence = preview.evidence;
        let mut outcome = self.wire_outcome(preview.outcome, self.session.revision(), playhead);
        outcome.diff = Some(preview.diff);
        outcome.warnings = preview.warnings;
        outcome.anchor = Some(anchor);
        Ok(Reply::Preview(nle_protocol::Preview { outcome, evidence }))
    }

    pub(super) fn intent_approve(&mut self, id: u64, by: Actor) -> Result<Reply, RpcError> {
        let store = self.intent_store();
        let mut intent = store.get(id).map_err(intent_rpc)?;
        intent.approve(&by).map_err(intent_rpc)?;
        store.save(&intent).map_err(intent_rpc)?;
        Ok(Reply::Intent(intent))
    }

    pub(super) fn intent_skip(
        &mut self,
        id: u64,
        by: Actor,
        policy: Option<String>,
        reason: &str,
    ) -> Result<Reply, RpcError> {
        let store = self.intent_store();
        let approval = ApprovalPolicy::load(self.session.path()).map_err(intent_rpc)?;
        let mut intent = store.get(id).map_err(intent_rpc)?;
        let policy_id = policy.as_deref().or(match &by {
            Actor::Policy(id) => Some(id.as_str()),
            _ => None,
        });
        intent
            .skip(&by, &approval, policy_id, reason)
            .map_err(intent_rpc)?;
        store.save(&intent).map_err(intent_rpc)?;
        Ok(Reply::Intent(intent))
    }

    pub(super) fn intent_reject(
        &mut self,
        id: u64,
        by: Actor,
        reason: &str,
    ) -> Result<Reply, RpcError> {
        let store = self.intent_store();
        let mut intent = store.get(id).map_err(intent_rpc)?;
        intent.reject(&by, reason).map_err(intent_rpc)?;
        store.save(&intent).map_err(intent_rpc)?;
        Ok(Reply::Intent(intent))
    }

    pub(super) fn intent_annotate(
        &mut self,
        id: u64,
        by: Actor,
        note: &str,
    ) -> Result<Reply, RpcError> {
        let store = self.intent_store();
        let mut intent = store.get(id).map_err(intent_rpc)?;
        intent.annotate(&by, note).map_err(intent_rpc)?;
        store.save(&intent).map_err(intent_rpc)?;
        Ok(Reply::Intent(intent))
    }

    pub(super) fn intent_apply(&mut self, id: u64, base_revision: u64) -> Result<Reply, RpcError> {
        self.ensure_writable()?;
        self.check_revision(base_revision)?;
        let store = self.intent_store();
        let mut intent = store.get(id).map_err(intent_rpc)?;
        if !matches!(intent.state, IntentState::Proposed | IntentState::Approved) {
            return Err(RpcError::invalid_params(format!(
                "cannot apply an intent in state {:?}",
                intent.state
            )));
        }
        let live = self.session.revision();
        if intent.base_revision != live {
            return Err(RpcError::revision_conflict_for(
                id,
                intent.base_revision,
                live,
            ));
        }
        let actions: Vec<&nle_core::Action> = intent_actions(&intent).collect();
        self.check_register_actions(actions.iter().copied())?;

        let before = self.session.project().playhead;
        let anchor_at = before;
        let before_project = self.session.project().clone();
        let before_active = before_project.active_id();
        let current = secs_f64(&before);
        let track = self.active_track();
        let anchor = playhead::edit_anchor(self.session.project(), current, track);
        let known_sequences: Vec<u32> = self
            .session
            .project()
            .sequences
            .iter()
            .map(|sequence| sequence.id)
            .collect();
        let batch = self
            .session
            .apply_intent_plan(&intent, current)
            .map_err(session_rpc)?;
        let sequences: Vec<u32> = self
            .session
            .project()
            .sequences
            .iter()
            .map(|sequence| sequence.id)
            .filter(|id| !known_sequences.contains(id))
            .collect();
        let mut outcome = batch.outcome;
        let warnings = batch.warnings;
        if !warnings.is_empty() {
            outcome.desc = format!("{} — {}", outcome.desc, warnings.join("; "));
        }
        let explicit = outcome.playhead.is_some();
        let target = playhead::land_batch(
            self.session.project(),
            current,
            track,
            anchor,
            &intent.actions,
            &outcome,
        );
        let playhead = target.and_then(|at| {
            self.session.set_playhead(at);
            let now = self.session.project().playhead;
            (explicit || now != before).then_some(now)
        });
        self.save_or_poison(outcome.changed, playhead.is_some())?;
        if playhead.is_some() {
            self.ownership.anchor_owner = self.ownership.client;
        }
        self.note_register_actions(actions.iter().copied());
        drop(actions);

        let revision = self.session.revision();
        if outcome.changed {
            self.events.push(Event::ProjectChanged { revision });
        }
        if intent.sequence_plan.is_some()
            || intent
                .alternate
                .as_ref()
                .is_some_and(|work| work.sequence_plan.is_some())
            || before_active != self.session.project().active_id()
        {
            self.events.push(Event::SequenceChanged {
                active: self.session.project().active_id(),
                revision,
            });
        }
        if let Some(at) = playhead {
            self.events.push(Event::Playhead { at });
        }
        let after = self.session.project().clone();
        let mut wire = self.wire_outcome(outcome, revision, playhead);
        wire.diff = Some(before_project.diff(&after));
        wire.warnings = warnings;
        wire.created = super::actions::created_segment_ids(&before_project, &after);
        wire.anchor = Some(anchor_at);
        // The project is durable and its events are queued; a failed final
        // store update is reported on the successful reply instead of hiding
        // the mutation behind an error response with no events. The reply
        // carries the stored state (pre-apply) on that failure, not a phantom
        // applied state that the next read contradicts.
        let mut stored = intent.clone();
        if let Err(error) = stored.mark_applied().and_then(|()| store.save(&stored)) {
            wire.warnings.push(format!(
                "project update saved, but intent store was not updated: {error}"
            ));
        } else {
            intent = stored;
        }
        Ok(Reply::IntentApply(Box::new(IntentApplied {
            intent,
            sequences,
            outcome: wire,
        })))
    }
}

/// The primary and alternate catalog actions, in the order the document
/// applies them. Every register/paste guard must walk both.
fn intent_actions(intent: &Intent) -> impl Iterator<Item = &nle_core::Action> {
    intent
        .actions
        .iter()
        .chain(intent.alternate.iter().flat_map(|work| work.actions.iter()))
}

/// Store/lifecycle refusals are the caller's; I/O and corrupt state are the
/// server's. A role refusal (`Agent` approve/skip) is invalid params like any
/// other rejected request, never a protocol failure.
pub(super) fn intent_rpc(error: IntentError) -> RpcError {
    let message = error.to_string();
    match error {
        IntentError::Io(_) | IntentError::Json(..) => RpcError::internal(message),
        IntentError::Invalid(_)
        | IntentError::NotFound(_)
        | IntentError::Refused(..)
        | IntentError::Flatten(_) => RpcError::invalid_params(message),
    }
}

fn session_rpc(error: crate::session::SessionError) -> RpcError {
    match error {
        crate::session::SessionError::Intent(error) => intent_rpc(error),
        crate::session::SessionError::Edit(error) => super::actions::edit_rpc(error),
        other => RpcError::internal(other.to_string()),
    }
}
