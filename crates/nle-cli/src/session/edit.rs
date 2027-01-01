#[cfg(feature = "tui")]
use nle_core::Batch;
use nle_core::edit::EditError;
#[cfg(all(test, feature = "tui"))]
use nle_core::edit::UndoOutcome;
use nle_core::{
    Action, BatchOutcome, Document, Outcome as ActionOutcome, PreviewOutcome, Project, Seconds,
    TrackKind, frames_to_seconds, grid_time, secs_f64,
};
use nle_protocol::{Outcome as WireOutcome, Preview as WirePreview, RpcError};

use super::playhead;
use super::remote::{remote_action_outcome, remote_edit_error};
use super::{Backend, Session, SessionError};

/// Check that `action` would apply to `doc` on a throwaway clone, without
/// touching the caller's pool, settings or history. Shared preflight for
/// `nile add` and the TUI's `:add`.
pub(crate) fn action_would_apply(
    doc: &Document,
    action: &Action,
    from: f64,
) -> Result<(), EditError> {
    let mut project = (**doc).clone();
    let mut history = nle_core::edit::History::default();
    nle_core::action::run_action(&mut project, &mut history, &mut None, action, from).map(|_| ())
}

/// Apply a planned batch to a throwaway copy and validate it. Preview callers
/// stay out of raw `EditOp::apply`; a plan that leaves an invalid timeline or
/// overflows is an error, not a panic.
#[cfg(feature = "tui")]
pub(crate) fn project_after_batch(project: &Project, batch: &Batch) -> Result<Project, EditError> {
    let mut probe = project.clone();
    for op in &batch.ops {
        op.apply(&mut probe)?;
    }
    probe.validate()?;
    Ok(probe)
}

impl Session {
    /// The blend at the playhead on `track`: its segment index, transition
    /// and start. A read-only query the TUI menu reaches through the session
    /// boundary instead of calling edit internals.
    #[cfg(feature = "tui")]
    pub(crate) fn transition_at(
        &self,
        track: usize,
        at: f64,
    ) -> Result<Option<(usize, nle_core::Transition, Seconds)>, EditError> {
        nle_core::edit::transition_at_on(self.project(), track, at)
    }

    /// Run one catalog action, recording it in the session's history and
    /// register. The caller decides whether to save.
    pub fn apply_action(&mut self, action: &Action, from: f64) -> Result<ActionOutcome, EditError> {
        let touched = super::action_touches_register(action);
        let outcome = match &mut self.backend {
            Backend::Direct { document, register } => document.edit(action, from, register),
            Backend::Remote(remote) => {
                let at = grid_time(remote.project.fps.as_ref(), from);
                let revision = remote.revision;
                let outcome = remote
                    .call(|client| client.apply(revision, vec![action.clone()], Some(at)))
                    .map_err(remote_edit_error)?;
                remote
                    .refresh_after(&outcome)
                    .map_err(|e| EditError::Remote(e.to_string()))?;
                remote_action_outcome(&outcome, remote.project.fps.as_ref())
            }
        };
        if outcome.is_ok() && touched {
            self.register_touched = true;
        }
        outcome
    }

    /// Run several actions as one undo step. Atomic: a failure restores the
    /// project, histories and register.
    pub fn apply_actions(
        &mut self,
        actions: &[Action],
        from: f64,
    ) -> Result<BatchOutcome, EditError> {
        let touched = actions.iter().any(super::action_touches_register);
        let outcome = match &mut self.backend {
            Backend::Direct { document, register } => {
                document.edit_actions(actions, from, register)
            }
            Backend::Remote(remote) => {
                let at = grid_time(remote.project.fps.as_ref(), from);
                let revision = remote.revision;
                let outcome = remote
                    .call(|client| client.apply(revision, actions.to_vec(), Some(at)))
                    .map_err(remote_edit_error)?;
                remote
                    .refresh_after(&outcome)
                    .map_err(|e| EditError::Remote(e.to_string()))?;
                Ok(BatchOutcome {
                    outcome: remote_action_outcome(&outcome, remote.project.fps.as_ref())?,
                    warnings: Vec::new(),
                })
            }
        };
        if outcome.is_ok() && touched {
            self.register_touched = true;
        }
        outcome
    }

    /// Direct-only prepared batch (an extend commit builds one before
    /// committing). The protocol sends catalog actions, not model ops.
    #[cfg(all(test, feature = "tui"))]
    pub fn apply(&mut self, batch: Batch, playhead: i64) -> Result<(), EditError> {
        match &mut self.backend {
            Backend::Direct { document, .. } => document.apply(batch, playhead),
            Backend::Remote(_) => Err(EditError::Remote(
                "a direct Batch cannot be sent to nile serve".into(),
            )),
        }
    }

    /// Preview a protocol batch against an explicit base revision. Direct
    /// sessions check the CAS against the loaded document; remote sessions
    /// send the same `action.preview` call the protocol/MCP use.
    pub fn preview_batch(
        &mut self,
        base_revision: u64,
        actions: &[Action],
        from: Option<Seconds>,
    ) -> Result<WireOutcome, SessionError> {
        match &mut self.backend {
            Backend::Direct { document, register } => {
                let actual = document.revision();
                if base_revision != actual {
                    return Err(revision_conflict(base_revision, actual).into());
                }
                let anchor = from.unwrap_or(document.project().playhead);
                let before = document.project().clone();
                let mut copy =
                    Document::with_histories(before.clone(), document.histories().clone());
                let mut cloned_register = register.clone();
                let batch = copy
                    .edit_actions(actions, secs_f64(&anchor), &mut cloned_register)
                    .map_err(SessionError::Edit)?;
                let diff = before.diff(copy.project());
                let playhead = batch
                    .outcome
                    .playhead
                    .map(|frame| frame_seconds(document.project().fps.as_ref(), frame))
                    .transpose()?;
                Ok(WireOutcome {
                    revision: actual,
                    depth: document.depth() as u64,
                    desc: batch.outcome.desc,
                    changed: batch.outcome.changed,
                    playhead,
                    diff: Some(diff),
                    warnings: batch.warnings,
                    created: Vec::new(),
                    anchor: Some(anchor),
                })
            }
            Backend::Remote(remote) => {
                let preview: WirePreview = remote
                    .call(|client| client.preview(base_revision, actions.to_vec(), from))
                    .map_err(SessionError::from)?;
                Ok(preview.outcome)
            }
        }
    }

    /// Apply a protocol batch at an explicit base revision and return the
    /// same outcome shape the server reports. Direct sessions mutate the
    /// document and land the shared playhead; the caller saves (after its
    /// stale-snapshot guard), while a remote call already saved on the server.
    pub fn apply_batch(
        &mut self,
        base_revision: u64,
        actions: &[Action],
        from: Option<Seconds>,
    ) -> Result<WireOutcome, SessionError> {
        let touched = actions.iter().any(super::action_touches_register);
        let outcome = match &mut self.backend {
            Backend::Direct { document, register } => {
                let actual = document.revision();
                if base_revision != actual {
                    return Err(revision_conflict(base_revision, actual).into());
                }
                let before_project = document.project().clone();
                let before_playhead = before_project.playhead;
                let current = secs_f64(&before_playhead);
                let track = before_project
                    .timeline
                    .tracks
                    .iter()
                    .position(|track| track.kind == TrackKind::Video)
                    .unwrap_or(0);
                let anchor = playhead::edit_anchor(&before_project, current, track);
                let anchor_at = from.unwrap_or(before_playhead);
                let batch = document
                    .edit_actions(actions, secs_f64(&anchor_at), register)
                    .map_err(SessionError::Edit)?;
                let mut outcome = batch.outcome;
                let warnings = batch.warnings;
                if !warnings.is_empty() {
                    outcome.desc = format!("{} — {}", outcome.desc, warnings.join("; "));
                }
                let explicit = outcome.playhead.is_some();
                let target = playhead::land_batch(
                    document.project(),
                    current,
                    track,
                    anchor,
                    actions,
                    &outcome,
                );
                let playhead = target.and_then(|at| {
                    document.set_playhead(at);
                    let now = document.project().playhead;
                    (explicit || now != before_playhead).then_some(now)
                });
                let after = document.project().clone();
                let revision = document.revision();
                let diff = before_project.diff(&after);
                let created = created_segment_ids(&before_project, &after);
                Ok(WireOutcome {
                    revision,
                    depth: document.depth() as u64,
                    desc: outcome.desc,
                    changed: outcome.changed,
                    playhead,
                    diff: Some(diff),
                    warnings,
                    created,
                    anchor: Some(anchor_at),
                })
            }
            Backend::Remote(remote) => {
                let outcome = remote
                    .call(|client| client.apply(base_revision, actions.to_vec(), from))
                    .map_err(SessionError::from)?;
                remote
                    .refresh_after(&outcome)
                    .map_err(|e| SessionError::Remote(e.to_string()))?;
                Ok(outcome)
            }
        };
        if outcome.is_ok() && touched {
            self.register_touched = true;
        }
        outcome
    }

    /// Run one action against a copy. The clone includes the history, so an
    /// undo/redo preview is real, and the cloned register keeps a preview yank
    /// away from the live clipboard.
    pub fn preview(&mut self, action: &Action, from: f64) -> Result<PreviewOutcome, EditError> {
        self.preview_actions(std::slice::from_ref(action), from)
    }

    /// Preview a batch against a copy; like [`Session::preview`], nothing is
    /// saved and the register is cloned.
    pub fn preview_actions(
        &mut self,
        actions: &[Action],
        from: f64,
    ) -> Result<PreviewOutcome, EditError> {
        match &mut self.backend {
            Backend::Direct { document, register } => {
                let before = document.project().clone();
                let mut document =
                    Document::with_histories(before.clone(), document.histories().clone());
                let mut register = register.clone();
                let batch = document.edit_actions(actions, from, &mut register)?;
                Ok(PreviewOutcome {
                    outcome: batch.outcome,
                    diff: before.diff(document.project()),
                    warnings: batch.warnings,
                    evidence: None,
                })
            }
            Backend::Remote(remote) => {
                let at = grid_time(remote.project.fps.as_ref(), from);
                let revision = remote.revision;
                let preview: WirePreview = remote
                    .call(|client| client.preview(revision, actions.to_vec(), Some(at)))
                    .map_err(remote_edit_error)?;
                let diff = preview.outcome.diff.clone().unwrap_or_default();
                let warnings = preview.outcome.warnings.clone();
                let outcome = WireOutcome {
                    revision: preview.outcome.revision,
                    depth: preview.outcome.depth,
                    desc: preview.outcome.desc,
                    changed: preview.outcome.changed,
                    playhead: preview.outcome.playhead,
                    diff: None,
                    warnings: Vec::new(),
                    created: Vec::new(),
                    anchor: None,
                };
                Ok(PreviewOutcome {
                    outcome: remote_action_outcome(&outcome, remote.project.fps.as_ref())?,
                    diff,
                    warnings,
                    evidence: None,
                })
            }
        }
    }

    #[cfg(all(test, feature = "tui"))]
    pub fn undo(&mut self) -> Result<UndoOutcome, EditError> {
        match &mut self.backend {
            Backend::Direct { document, .. } => document.undo(),
            Backend::Remote(remote) => {
                Err(EditError::Remote(remote.failed.clone().unwrap_or_else(
                    || "undo/redo is not wired for a remote session".into(),
                )))
            }
        }
    }

    #[cfg(all(test, feature = "tui"))]
    pub fn can_undo(&self) -> bool {
        match &self.backend {
            Backend::Direct { document, .. } => document.can_undo(),
            Backend::Remote(remote) => remote.depth > 0,
        }
    }

    /// Direct-only whole-track edit for tests.
    #[cfg(all(test, feature = "tui"))]
    pub fn edit_tracks<F>(&mut self, playhead: i64, edit: F) -> Result<String, EditError>
    where
        F: FnOnce(&mut Project) -> Result<String, EditError>,
    {
        match &mut self.backend {
            Backend::Direct { document, .. } => document.edit_tracks(playhead, edit),
            Backend::Remote(_) => Err(EditError::Remote(
                "track-list edits need the direct session".into(),
            )),
        }
    }
}

fn revision_conflict(expected: u64, actual: u64) -> RpcError {
    RpcError {
        code: nle_protocol::REVISION_CONFLICT,
        message: format!("revision conflict: expected {expected}, actual {actual}"),
        data: Some(serde_json::json!({ "expected": expected, "actual": actual })),
    }
}

fn frame_seconds(fps: Option<&Seconds>, frame: i64) -> Result<Seconds, SessionError> {
    match fps {
        Some(fps) => frames_to_seconds(frame, *fps).ok_or_else(|| {
            SessionError::Rpc(RpcError::internal(format!(
                "playhead frame {frame} is not representable at the project frame rate"
            )))
        }),
        None => Ok(Seconds::from_integer(frame)),
    }
}

fn created_segment_ids(before: &Project, after: &Project) -> Vec<u32> {
    let active = after.active_id();
    let Some(sequence) = after.sequence(active) else {
        return Vec::new();
    };
    let mut old = Vec::new();
    if let Some(before) = before.sequence(active) {
        for track in &before.timeline.tracks {
            old.extend(track.segments.iter().filter_map(segment_id));
        }
    }
    sequence
        .timeline
        .tracks
        .iter()
        .flat_map(|track| track.segments.iter())
        .filter_map(segment_id)
        .filter(|id| !old.contains(id))
        .collect()
}

fn segment_id(segment: &nle_core::timeline::Segment) -> Option<u32> {
    match segment {
        nle_core::timeline::Segment::Clip(clip) => Some(clip.id),
        nle_core::timeline::Segment::Transition(transition) => Some(transition.id),
        nle_core::timeline::Segment::Text(text) => Some(text.id),
        nle_core::timeline::Segment::Adjustment(adjustment) => Some(adjustment.id),
        nle_core::timeline::Segment::Sequence(nested) => Some(nested.id),
        nle_core::timeline::Segment::Gap(_) => None,
    }
}
