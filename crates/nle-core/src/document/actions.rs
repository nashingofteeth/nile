//! Running catalog actions and batches through the document, plus the undo
//! and redo entry points.

use super::{BatchOutcome, Document};
use crate::action::{self, Action, Outcome, Register};
use crate::edit::{Batch, EditError, UndoOutcome};
use crate::time::frame_of;

impl Document {
    /// Run one catalog action, recording it in the history. Clamp notes and
    /// dropped-annotation warnings are appended to the outcome's description:
    /// a one-shot CLI/TUI edit has no other channel for them (the preview
    /// path returns them structured through [`Document::edit_actions`]).
    pub fn edit(
        &mut self,
        action: &Action,
        from: f64,
        register: &mut Option<Register>,
    ) -> Result<Outcome, EditError> {
        self.clear_warnings();
        let mut outcome = self.edit_action(action, from, register);
        let warnings = self.drain_warnings();
        if let Ok(outcome) = &mut outcome
            && !warnings.is_empty()
        {
            outcome.desc = format!("{} — {}", outcome.desc, warnings.join("; "));
        }
        outcome
    }

    pub(super) fn edit_action(
        &mut self,
        action: &Action,
        from: f64,
        register: &mut Option<Register>,
    ) -> Result<Outcome, EditError> {
        let active = self.project.active_id();
        let history = self.histories.get_mut(active);
        action::run_action(&mut self.project, history, register, action, from)
    }

    fn clear_warnings(&mut self) {
        let active = self.project.active_id();
        self.histories.get_mut(active).clear_warnings();
    }

    pub(super) fn drain_warnings(&mut self) -> Vec<String> {
        let active = self.project.active_id();
        self.histories.get_mut(active).drain_warnings()
    }

    /// Apply a raw batch. The caller owns the track-sync contract: a
    /// length-changing edit on the base video track must go through
    /// `Action::Extend` (`apply_synced`), not this raw entry.
    pub fn apply(&mut self, batch: Batch, playhead: i64) -> Result<(), EditError> {
        self.clear_warnings();
        let result = {
            let active = self.project.active_id();
            let history = self.histories.get_mut(active);
            history.apply(&mut self.project, batch, playhead)
        };
        self.clear_warnings();
        result.map(|_| ())
    }

    /// Run several catalog actions as one undo step. The project, every
    /// history stack and the register are snapshotted first: a failure in any
    /// action restores all three, so a refused batch leaves no trace. A
    /// one-action batch is the normal [`Document::edit`] path.
    pub fn edit_actions(
        &mut self,
        actions: &[Action],
        from: f64,
        register: &mut Option<Register>,
    ) -> Result<BatchOutcome, EditError> {
        if actions.is_empty() {
            return Err(EditError::EmptyBatch);
        }
        if actions.len() > 1
            && actions
                .iter()
                .any(|action| matches!(action, Action::Undo | Action::Redo))
        {
            return Err(EditError::BatchUndoRedo);
        }

        let project = self.project.clone();
        let histories = self.histories.clone();
        let saved_register = register.clone();
        let active = self.project.active_id();
        let depth = self.depth();
        self.histories.get_mut(active).clear_warnings();
        self.histories.get_mut(active).set_defer_annotations(true);
        let result = (|| -> Result<BatchOutcome, EditError> {
            if actions.len() == 1 {
                let outcome = self.edit_action(&actions[0], from, register)?;
                self.histories.get_mut(active).set_defer_annotations(false);
                // A dangling timeline annotation is refused with its id and
                // source/time instead of being silently dropped; a batch can
                // repair it first with `AnnotationRetarget`.
                self.project.validate()?;
                debug_assert!(
                    self.project.invariants_for_edit().is_ok(),
                    "model invariants after edit_actions: {:?}",
                    self.project.invariants_for_edit()
                );
                let warnings = self.drain_warnings();
                return Ok(BatchOutcome { outcome, warnings });
            }

            self.histories.get_mut(active).begin_batch();
            let mut descs = Vec::with_capacity(actions.len());
            let mut changed = false;
            let mut playhead = None;
            for action in actions {
                let outcome = self.edit_action(action, from, register)?;
                changed |= outcome.changed;
                if let Some(frame) = outcome.playhead {
                    playhead = Some(frame);
                }
                descs.push(outcome.desc);
            }
            self.histories.get_mut(active).set_defer_annotations(false);
            self.project.validate()?;
            debug_assert!(
                self.project.invariants_for_edit().is_ok(),
                "model invariants after edit_actions: {:?}",
                self.project.invariants_for_edit()
            );
            let added = self.depth().saturating_sub(depth);
            if added > 1 {
                let desc = format!("batch: {}", descs.join(" · "));
                let anchor = frame_of(self.project.fps.as_ref(), from);
                self.histories
                    .get_mut(active)
                    .group_newest(added, desc.clone(), anchor)?;
                self.histories.get_mut(active).end_batch();
                let warnings = self.drain_warnings();
                return Ok(BatchOutcome {
                    outcome: Outcome {
                        desc,
                        changed,
                        playhead,
                    },
                    warnings,
                });
            }
            self.histories.get_mut(active).end_batch();
            let warnings = self.drain_warnings();
            Ok(BatchOutcome {
                outcome: Outcome {
                    desc: descs.join(" · "),
                    changed,
                    playhead,
                },
                warnings,
            })
        })();
        if result.is_err() {
            self.project = project;
            self.histories = histories;
            *register = saved_register;
        }
        result
    }

    /// Undo the active sequence's newest change.
    pub fn undo(&mut self) -> Result<UndoOutcome, EditError> {
        let active = self.project.active_id();
        let history = self.histories.get_mut(active);
        history.undo(&mut self.project)
    }

    /// Redo the active sequence's newest undone change.
    pub fn redo(&mut self) -> Result<UndoOutcome, EditError> {
        let active = self.project.active_id();
        let history = self.histories.get_mut(active);
        history.redo(&mut self.project)
    }

    /// Whether the active sequence has something to undo.
    pub fn can_undo(&self) -> bool {
        self.history().can_undo()
    }

    /// Whether the active sequence has something to redo.
    pub fn can_redo(&self) -> bool {
        self.history().can_redo()
    }

    /// Number of undo entries on the active sequence.
    pub fn depth(&self) -> usize {
        self.history().depth()
    }
}
