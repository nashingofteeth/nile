//! Intent lifecycle through a session: the file-backed store for a direct
//! session, the typed protocol for one attached to `nile serve`.
//!
//! Only `apply` writes the project. The store calls (list/get/propose/approve/
//! skip/reject) never bump the project revision; `apply_intent` runs the
//! intent's sequence plan and typed work as one undo batch, saves through the
//! usual guarded path, then marks the intent applied.

use nle_core::{Actor, ApprovalPolicy, BatchOutcome, Intent, IntentState, IntentStore, secs_f64};
use nle_protocol::{IntentApplied as WireIntentApplied, IntentSummary, Preview as WirePreview};

use super::remote::{remote_action_outcome, remote_edit_error};
use super::{Backend, Session, SessionError};

/// A local apply's result: the applied intent, the edit outcome and the
/// playhead the caller should emit/announce.
pub(crate) struct AppliedIntent {
    pub(crate) intent: Intent,
    pub(crate) outcome: nle_core::Outcome,
    /// Where the apply landed; `nile serve` computes its own event from the
    /// same outcome, so the CLI/TUI only read this when they need to.
    #[allow(dead_code)]
    pub(crate) playhead: Option<nle_core::Seconds>,
    /// Sequences created by this apply, primary first. The CLI only prints the
    /// primary; the server builds its own reply from the same apply.
    #[allow(dead_code)]
    pub(crate) sequences: Vec<u32>,
}

impl Session {
    fn intent_store(&self) -> IntentStore {
        IntentStore::at(&self.path)
    }

    /// List stored intent summaries, optionally filtered to one sequence.
    pub(crate) fn list_intents(
        &mut self,
        sequence: Option<u32>,
    ) -> Result<Vec<IntentSummary>, SessionError> {
        match &mut self.backend {
            Backend::Direct { .. } => {
                let intents = self.intent_store().list()?;
                Ok(intents
                    .iter()
                    .filter(|intent| sequence.is_none_or(|id| intent.sequence == id))
                    .map(IntentSummary::from)
                    .collect())
            }
            Backend::Remote(remote) => Ok(remote
                .call(|client| client.intents(sequence))
                .map_err(remote_edit_error)?
                .intents),
        }
    }

    /// Read one intent by id.
    pub(crate) fn get_intent(&mut self, id: u64) -> Result<Intent, SessionError> {
        match &mut self.backend {
            Backend::Direct { .. } => Ok(self.intent_store().get(id)?),
            Backend::Remote(remote) => Ok(remote
                .call(|client| client.intent(id))
                .map_err(remote_edit_error)?),
        }
    }

    /// Simulate an intent against the live project. A read.
    pub(crate) fn preview_intent(
        &mut self,
        id: u64,
    ) -> Result<nle_core::PreviewOutcome, SessionError> {
        let store = IntentStore::at(&self.path);
        match &mut self.backend {
            Backend::Direct { document, register } => {
                let intent = store.get(id)?;
                Ok(document.preview_intent_with_alternate(
                    intent.sequence_plan.as_ref(),
                    intent.sequence,
                    &intent.actions,
                    &intent.expectations,
                    intent.alternate.as_ref(),
                    secs_f64(&document.project().playhead),
                    register,
                )?)
            }
            Backend::Remote(remote) => {
                let preview = remote
                    .call(|client| client.preview_intent(id))
                    .map_err(remote_edit_error)?;
                Ok(preview_outcome(preview, remote.project.fps.as_ref())?)
            }
        }
    }

    /// Approve an intent. Only a human may; the core refuses anything else.
    pub(crate) fn approve_intent(&mut self, id: u64, by: Actor) -> Result<Intent, SessionError> {
        let store = self.intent_store();
        match &mut self.backend {
            Backend::Direct { .. } => {
                let mut intent = store.get(id)?;
                intent.approve(&by)?;
                store.save(&intent)?;
                Ok(intent)
            }
            Backend::Remote(remote) => Ok(remote
                .call(|client| client.approve_intent(id, by))
                .map_err(remote_edit_error)?),
        }
    }

    /// Skip approval under the configured policy.
    pub(crate) fn skip_intent(
        &mut self,
        id: u64,
        by: Actor,
        policy: Option<String>,
        reason: &str,
    ) -> Result<Intent, SessionError> {
        let store = self.intent_store();
        match &mut self.backend {
            Backend::Direct { .. } => {
                let approval = ApprovalPolicy::load(&self.path)?;
                let mut intent = store.get(id)?;
                intent.skip(&by, &approval, policy_id(policy.as_deref(), &by), reason)?;
                store.save(&intent)?;
                Ok(intent)
            }
            Backend::Remote(remote) => Ok(remote
                .call(|client| client.skip_intent(id, by, policy, reason))
                .map_err(remote_edit_error)?),
        }
    }

    /// Reject an intent. Only a human may.
    pub(crate) fn reject_intent(
        &mut self,
        id: u64,
        by: Actor,
        reason: &str,
    ) -> Result<Intent, SessionError> {
        let store = self.intent_store();
        match &mut self.backend {
            Backend::Direct { .. } => {
                let mut intent = store.get(id)?;
                intent.reject(&by, reason)?;
                store.save(&intent)?;
                Ok(intent)
            }
            Backend::Remote(remote) => Ok(remote
                .call(|client| client.reject_intent(id, by, reason))
                .map_err(remote_edit_error)?),
        }
    }

    /// Apply an intent under CAS: `base_revision` must match the live project
    /// and the proposal's own `base_revision`, and approval/skip must be in
    /// place. One undo batch; then mark and persist the store.
    pub(crate) fn apply_intent(
        &mut self,
        id: u64,
        base_revision: u64,
    ) -> Result<AppliedIntent, SessionError> {
        let store = self.intent_store();
        match &mut self.backend {
            Backend::Direct { .. } => {
                let mut intent = store.get(id)?;
                let live = self.revision();
                if base_revision != live {
                    return Err(conflict(base_revision, live));
                }
                if !matches!(intent.state, IntentState::Proposed | IntentState::Approved) {
                    return Err(SessionError::Intent(nle_core::IntentError::Invalid(
                        format!("cannot apply an intent in state {:?}", intent.state),
                    )));
                }
                if !intent.may_apply() {
                    return Err(SessionError::Intent(nle_core::IntentError::Invalid(
                        "intent still requires approval or a policy skip".into(),
                    )));
                }
                if intent.base_revision != live {
                    return Err(conflict(intent.base_revision, live));
                }
                let current = secs_f64(&self.project().playhead);
                let track = self
                    .project()
                    .timeline
                    .tracks
                    .iter()
                    .position(|track| track.kind == nle_core::TrackKind::Video)
                    .unwrap_or(0);
                let anchor = super::playhead::edit_anchor(self.project(), current, track);
                let known_sequences: Vec<u32> = self
                    .project()
                    .sequences
                    .iter()
                    .map(|sequence| sequence.id)
                    .collect();
                let batch = self.apply_intent_plan(&intent, current)?;
                let sequences: Vec<u32> = self
                    .project()
                    .sequences
                    .iter()
                    .map(|sequence| sequence.id)
                    .filter(|id| !known_sequences.contains(id))
                    .collect();
                let explicit = batch.outcome.playhead.is_some();
                let target = super::playhead::land_batch(
                    self.project(),
                    current,
                    track,
                    anchor,
                    &intent.actions,
                    &batch.outcome,
                );
                let before = self.project().playhead;
                if let Some(at) = target {
                    self.set_playhead(at);
                }
                let now = self.project().playhead;
                let playhead = target.and_then(|_| (explicit || now != before).then_some(now));
                self.save_if(batch.outcome.changed, playhead.is_some())?;
                intent.mark_applied()?;
                store.save(&intent)?;
                Ok(AppliedIntent {
                    intent,
                    outcome: batch.outcome,
                    playhead,
                    sequences,
                })
            }
            Backend::Remote(remote) => {
                let applied: WireIntentApplied = remote
                    .call(|client| client.apply_intent(id, base_revision))
                    .map_err(remote_edit_error)?;
                remote
                    .refresh_after(&applied.outcome)
                    .map_err(|e| SessionError::Remote(e.to_string()))?;
                let outcome = remote_action_outcome(&applied.outcome, remote.project.fps.as_ref())?;
                Ok(AppliedIntent {
                    intent: applied.intent,
                    playhead: applied.outcome.playhead,
                    sequences: applied.sequences,
                    outcome,
                })
            }
        }
    }

    /// Apply the intent's typed work to the document without saving or
    /// marking the store. `nile serve` uses this so it keeps its own poison
    /// and event path around the save.
    pub(crate) fn apply_intent_plan(
        &mut self,
        intent: &Intent,
        from: f64,
    ) -> Result<BatchOutcome, SessionError> {
        match &mut self.backend {
            Backend::Direct { document, register } => Ok(document.apply_intent_with_alternate(
                intent.sequence_plan.as_ref(),
                intent.sequence,
                &intent.actions,
                &intent.expectations,
                intent.alternate.as_ref(),
                from,
                register,
            )?),
            Backend::Remote(_) => Err(SessionError::Remote(
                "an intent's model plan needs a direct session".into(),
            )),
        }
    }
}

/// The policy id to pass: the request's, and otherwise the actor's own id.
fn policy_id<'a>(policy: Option<&'a str>, actor: &'a Actor) -> Option<&'a str> {
    policy.or(match actor {
        Actor::Policy(id) => Some(id.as_str()),
        _ => None,
    })
}

fn conflict(base_revision: u64, live: u64) -> SessionError {
    SessionError::Remote(format!(
        "revision conflict: built on {base_revision}, the project is at {live}"
    ))
}

fn preview_outcome(
    preview: WirePreview,
    fps: Option<&nle_core::Seconds>,
) -> Result<nle_core::PreviewOutcome, SessionError> {
    Ok(nle_core::PreviewOutcome {
        outcome: remote_action_outcome(&preview.outcome, fps)?,
        diff: preview.diff,
        warnings: preview.warnings,
    })
}
