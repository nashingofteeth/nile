use nle_core::edit::{EditError, UndoOutcome};
use nle_core::{
    Action, Batch, BatchOutcome, Document, Outcome as ActionOutcome, PreviewOutcome, Project,
    grid_time,
};
use nle_protocol::{Outcome as WireOutcome, Preview as WirePreview};

use super::remote::{remote_action_outcome, remote_edit_error};
use super::{Backend, Session};

impl Session {

    /// Run one catalog action, recording it in the session's history and
    /// register. The caller decides whether to save.
    pub fn apply_action(&mut self, action: &Action, from: f64) -> Result<ActionOutcome, EditError> {
        match &mut self.backend {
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
        }
    }

    /// Run several actions as one undo step. Atomic: a failure restores the
    /// project, histories and register.
    pub fn apply_actions(
        &mut self,
        actions: &[Action],
        from: f64,
    ) -> Result<BatchOutcome, EditError> {
        match &mut self.backend {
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
        }
    }

    /// Direct-only prepared batch (an extend commit builds one before
    /// committing). The protocol sends catalog actions, not model ops.
    #[allow(dead_code)] // test fixtures and direct-only paths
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
                let outcome = WireOutcome {
                    revision: preview.outcome.revision,
                    depth: preview.outcome.depth,
                    desc: preview.outcome.desc,
                    changed: preview.outcome.changed,
                    playhead: preview.outcome.playhead,
                };
                Ok(PreviewOutcome {
                    outcome: remote_action_outcome(&outcome, remote.project.fps.as_ref())?,
                    diff: preview.diff,
                    warnings: preview.warnings,
                })
            }
        }
    }

    #[allow(dead_code)] // test fixtures and direct-only paths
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

    #[allow(dead_code)] // test fixtures and direct-only paths
    pub fn redo(&mut self) -> Result<UndoOutcome, EditError> {
        match &mut self.backend {
            Backend::Direct { document, .. } => document.redo(),
            Backend::Remote(remote) => {
                Err(EditError::Remote(remote.failed.clone().unwrap_or_else(
                    || "undo/redo is not wired for a remote session".into(),
                )))
            }
        }
    }

    #[allow(dead_code)] // test fixtures and direct-only paths
    pub fn can_undo(&self) -> bool {
        match &self.backend {
            Backend::Direct { document, .. } => document.can_undo(),
            Backend::Remote(remote) => remote.depth > 0,
        }
    }

    #[allow(dead_code)] // test fixtures and direct-only paths
    pub fn can_redo(&self) -> bool {
        match &self.backend {
            Backend::Direct { document, .. } => document.can_redo(),
            Backend::Remote(_) => false,
        }
    }

    /// Direct-only whole-track edit (test fixtures and track actions).
    #[allow(dead_code)] // test fixtures and direct-only paths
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
