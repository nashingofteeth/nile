//! Intent lifecycle through a session: the file-backed store for a direct
//! session, the typed protocol for one attached to `nile serve`.
//!
//! Only `apply` writes the project. The store calls (list/get/propose/approve/
//! skip/reject) never bump the project revision; `apply_intent` runs the
//! intent's sequence plan and typed work as one undo batch, saves through the
//! usual guarded path, then marks the intent applied.

use nle_core::{
    Actor, ApprovalPolicy, BatchOutcome, EvidenceBundle, Intent, IntentState, PlayheadAnchor,
    PlayheadEvidence, Seconds, TrackKind, frame_to_secs, grid_time, secs_f64,
};
use nle_protocol::{
    ClientError, IntentApplied as WireIntentApplied, IntentSummary, Preview as WirePreview,
};
use nle_store::prelude::*;
use nle_store::{AnalysisStores, IntentStore};

use super::playhead;
use super::remote::remote_action_outcome;
use super::{Backend, Session, SessionError};

/// A local apply's result: the applied intent, the edit outcome and any
/// post-save warning the caller should surface.
pub(crate) struct AppliedIntent {
    pub(crate) intent: Intent,
    pub(crate) outcome: nle_core::Outcome,
    pub(crate) warnings: Vec<String>,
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
                .map_err(remote_intent_error)?
                .intents),
        }
    }

    /// Read one intent by id.
    pub(crate) fn get_intent(&mut self, id: u64) -> Result<Intent, SessionError> {
        match &mut self.backend {
            Backend::Direct { .. } => Ok(self.intent_store().get(id)?),
            Backend::Remote(remote) => Ok(remote
                .call(|client| client.intent(id))
                .map_err(remote_intent_error)?),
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
                let live = document.revision();
                if intent.base_revision != live {
                    return Err(SessionError::Intent(nle_core::IntentError::Invalid(
                        format!(
                            "intent #{id}: revision conflict (built on {}, project is at {live}); re-propose it",
                            intent.base_revision
                        ),
                    )));
                }
                let before = document.project().clone();
                let before_playhead = before.playhead;
                let current = secs_f64(&before_playhead);
                let track = before
                    .timeline
                    .tracks
                    .iter()
                    .position(|track| track.kind == TrackKind::Video)
                    .unwrap_or(0);
                let anchor = playhead::edit_anchor(&before, current, track);
                let evidence_anchor = anchor.as_ref().map(evidence_anchor);
                let (mut preview, after, new_expectations) =
                    document.preview_intent_run(&intent, current, register)?;
                let target = playhead::land_batch(
                    &after,
                    current,
                    track,
                    anchor,
                    &intent.actions,
                    &preview.outcome,
                );
                let explicit = preview.outcome.playhead.map(|frame| {
                    predicted_playhead(&after, frame_to_secs(after.fps.as_ref(), frame))
                });
                let after_playhead = if let Some(at) = target {
                    let mut landed = after.clone();
                    landed.set_playhead(at);
                    landed.playhead
                } else {
                    after.playhead
                };
                let evidence = EvidenceBundle::build(
                    &before,
                    &after,
                    &new_expectations,
                    &intent,
                    PlayheadEvidence {
                        sequence_before: before.active_id(),
                        sequence_after: after.active_id(),
                        before: before_playhead,
                        anchor: evidence_anchor,
                        explicit,
                        after: after_playhead,
                        moved: before.active_id() != after.active_id()
                            || after_playhead != before_playhead,
                    },
                    &AnalysisStores::at(&self.path),
                )?;
                preview.evidence = Some(evidence);
                Ok(preview)
            }
            Backend::Remote(remote) => {
                let preview = remote
                    .call(|client| client.preview_intent(id))
                    .map_err(remote_intent_error)?;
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
                .map_err(remote_intent_error)?),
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
                .map_err(remote_intent_error)?),
        }
    }

    /// Attach or clear a human reviewer note on an intent. Store-only.
    #[cfg(feature = "tui")]
    pub(crate) fn annotate_intent(
        &mut self,
        id: u64,
        by: Actor,
        note: &str,
    ) -> Result<Intent, SessionError> {
        let store = self.intent_store();
        match &mut self.backend {
            Backend::Direct { .. } => {
                let mut intent = store.get(id)?;
                intent.annotate(&by, note)?;
                store.save(&intent)?;
                Ok(intent)
            }
            Backend::Remote(remote) => remote
                .call(|client| client.annotate_intent(id, by, note))
                .map_err(remote_intent_error),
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
                .map_err(remote_intent_error)?),
        }
    }

    /// Apply an intent under CAS: `base_revision` must match the live project
    /// and the proposal's own `base_revision`. One undo batch; then mark and
    /// persist the store. Proposed intents may apply directly.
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
                let batch = self.apply_intent_plan(&intent, current)?;
                let outcome = batch.outcome;
                let mut warnings = batch.warnings;
                let explicit = outcome.playhead.is_some();
                let target = super::playhead::land_batch(
                    self.project(),
                    current,
                    track,
                    anchor,
                    &intent.actions,
                    &outcome,
                );
                let before = self.project().playhead;
                if let Some(at) = target {
                    self.set_playhead(at);
                }
                let now = self.project().playhead;
                let playhead = target.and_then(|_| (explicit || now != before).then_some(now));
                self.save_if(outcome.changed, playhead.is_some())?;
                let mut stored = intent.clone();
                if let Err(error) = stored.mark_applied().and_then(|()| store.save(&stored)) {
                    warnings.push(format!(
                        "project update saved, but intent store was not updated: {error}"
                    ));
                } else {
                    intent = stored;
                }
                Ok(AppliedIntent {
                    intent,
                    outcome,
                    warnings,
                })
            }
            Backend::Remote(remote) => {
                let applied: WireIntentApplied = remote
                    .call(|client| client.apply_intent(id, base_revision))
                    .map_err(remote_intent_error)?;
                remote
                    .refresh_after(&applied.outcome)
                    .map_err(|e| SessionError::Remote(e.to_string()))?;
                let warnings = applied.outcome.warnings.clone();
                let outcome = remote_action_outcome(&applied.outcome, remote.project.fps.as_ref())?;
                Ok(AppliedIntent {
                    intent: applied.intent,
                    outcome,
                    warnings,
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
            Backend::Direct { document, register } => {
                let previous = document.actor().clone();
                document.set_actor(intent.actor.clone());
                let outcome = document.apply_intent_with_alternate(
                    intent.sequence_plan.as_ref(),
                    intent.sequence,
                    &intent.actions,
                    &intent.expectations,
                    intent.alternate.as_ref(),
                    from,
                    register,
                );
                document.set_actor(previous);
                Ok(outcome?)
            }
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

/// Keep a typed revision conflict's expected/actual revisions in the CLI/TUI
/// message, matching the direct session's wording.
fn remote_intent_error(error: ClientError) -> SessionError {
    match error {
        ClientError::Server(rpc) => match rpc.revision_conflict_data() {
            Some(conflict) => {
                let id = conflict
                    .intent
                    .map(|id| format!("intent #{id}: "))
                    .unwrap_or_default();
                SessionError::Remote(format!(
                    "{id}revision conflict: built on {}, the project is at {}",
                    conflict.expected, conflict.actual
                ))
            }
            None => SessionError::Rpc(rpc),
        },
        other => SessionError::Remote(other.to_string()),
    }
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
        diff: preview.outcome.diff.clone().unwrap_or_default(),
        warnings: preview.outcome.warnings.clone(),
        evidence: preview.evidence,
    })
}

/// What the playhead policy anchored to, for the evidence bundle.
fn evidence_anchor(anchor: &playhead::Anchor) -> PlayheadAnchor {
    match anchor {
        playhead::Anchor::Media(media) => PlayheadAnchor::Clip {
            clip: media.id,
            source: media.source,
        },
        playhead::Anchor::Gap(gap) => match gap.anchored {
            Some(playhead::AnchoredSegment::Text(id)) => PlayheadAnchor::Text { id },
            Some(playhead::AnchoredSegment::Adjustment(id)) => PlayheadAnchor::Adjustment { id },
            Some(playhead::AnchoredSegment::Sequence(_)) => PlayheadAnchor::Gap,
            Some(playhead::AnchoredSegment::Transition(id)) => PlayheadAnchor::Transition { id },
            None => PlayheadAnchor::Gap,
        },
    }
}

/// The playhead a real apply would store: snapped to the grid and clamped.
fn predicted_playhead(project: &nle_core::Project, at: f64) -> Seconds {
    grid_time(project.fps.as_ref(), at).clamp(Seconds::from_integer(0), project.last_frame())
}

#[cfg(test)]
mod tests {
    use super::remote_intent_error;
    use nle_protocol::{ClientError, RpcError};

    #[test]
    fn a_remote_revision_conflict_keeps_expected_actual_and_intent() {
        let error = remote_intent_error(ClientError::Server(RpcError::revision_conflict_for(
            3, 7, 9,
        )));
        let text = error.to_string();
        assert!(text.contains("intent #3"), "{text}");
        assert!(text.contains("built on 7"), "{text}");
        assert!(text.contains("project is at 9"), "{text}");
    }
}
