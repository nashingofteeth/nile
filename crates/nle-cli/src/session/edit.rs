use nle_core::edit::EditError;
#[cfg(all(test, feature = "tui"))]
use nle_core::edit::UndoOutcome;
use nle_core::{
    Action, BatchOutcome, Document, Outcome as ActionOutcome, PreviewOutcome, grid_time,
};
#[cfg(all(test, feature = "tui"))]
use nle_core::{Batch, Project};
use nle_protocol::{Outcome as WireOutcome, Preview as WirePreview};

use super::remote::{remote_action_outcome, remote_edit_error};
use super::{Backend, Session};

impl Session {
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
