//! Applying an intent's typed work: the sequence plan first, then each work
//! item's action batch and expectations as **one** undo entry on its target
//! sequence's stack.
//!
//! Sequence creation is not an undoable model write anywhere else in nile, so
//! the plan is applied like `sequence.add`/`derive` (revision bumped, no undo
//! entry). The actions and expectations that follow are grouped per work item,
//! so one undo reverses that item's reversible changes while leaving the
//! created sequence in place. An alternate on another derived sequence keeps
//! its own stack; undo reverses the active stack only.

use super::{BatchOutcome, Document, PreviewOutcome};
use crate::AudioSource;
use crate::action::{Action, Outcome, Register};
use crate::annotation::AnnotationKind;
use crate::edit::EditError;
use crate::intent::{IntentExpectation, IntentSequence, IntentWork};
use crate::time::frame_of;

impl Document {
    /// Apply an intent's plan, actions and expectations as one batch.
    ///
    /// The sequence plan (if any) runs first and its new sequence becomes
    /// active, so every action addresses the intent's target. Any failure
    /// restores the project, every history stack and the register.
    pub fn apply_intent(
        &mut self,
        plan: Option<&IntentSequence>,
        sequence: u32,
        actions: &[Action],
        expectations: &[IntentExpectation],
        from: f64,
        register: &mut Option<Register>,
    ) -> Result<BatchOutcome, EditError> {
        self.apply_intent_with_alternate(
            plan,
            sequence,
            actions,
            expectations,
            None,
            from,
            register,
        )
    }

    /// Apply an intent plus an optional second piece of work under one
    /// rollback. The alternate is how a dual-aspect clip gets both sequences
    /// from one approval/CAS check; each piece still groups its own actions on
    /// its sequence's undo stack.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_intent_with_alternate(
        &mut self,
        plan: Option<&IntentSequence>,
        sequence: u32,
        actions: &[Action],
        expectations: &[IntentExpectation],
        alternate: Option<&IntentWork>,
        from: f64,
        register: &mut Option<Register>,
    ) -> Result<BatchOutcome, EditError> {
        let project = self.project.clone();
        let histories = self.histories.clone();
        let saved_register = register.clone();
        let primary = self
            .apply_intent_inner(plan, sequence, actions, expectations, from, register)
            .and_then(|primary| {
                let Some(work) = alternate else {
                    return Ok(primary);
                };
                let primary_sequence = self.project.active_id();
                let second = self.apply_intent_inner(
                    work.sequence_plan.as_ref(),
                    work.sequence,
                    &work.actions,
                    &work.expectations,
                    from,
                    register,
                )?;
                // Leave the primary aspect active; the caller still knows the
                // alternate id (and its report/render targets it explicitly).
                self.select_sequence(primary_sequence)?;
                Ok(combine(primary, second))
            });
        match primary {
            Ok(outcome) => Ok(outcome),
            Err(error) => {
                self.project = project;
                self.histories = histories;
                *register = saved_register;
                Err(error)
            }
        }
    }

    /// Preview an intent against a copy. Nothing is saved; the cloned history
    /// keeps an undo/redo preview real and the cloned register keeps a
    /// preview paste away from the live clipboard.
    pub fn preview_intent(
        &mut self,
        plan: Option<&IntentSequence>,
        sequence: u32,
        actions: &[Action],
        expectations: &[IntentExpectation],
        from: f64,
        register: &mut Option<Register>,
    ) -> Result<PreviewOutcome, EditError> {
        self.preview_intent_with_alternate(
            plan,
            sequence,
            actions,
            expectations,
            None,
            from,
            register,
        )
    }

    /// Preview the primary work and an optional alternate against a copy.
    #[allow(clippy::too_many_arguments)]
    pub fn preview_intent_with_alternate(
        &mut self,
        plan: Option<&IntentSequence>,
        sequence: u32,
        actions: &[Action],
        expectations: &[IntentExpectation],
        alternate: Option<&IntentWork>,
        from: f64,
        register: &mut Option<Register>,
    ) -> Result<PreviewOutcome, EditError> {
        let before = self.project.clone();
        let mut document = Document::with_histories(before.clone(), self.histories.clone());
        let mut preview_register = register.clone();
        let batch = document.apply_intent_with_alternate(
            plan,
            sequence,
            actions,
            expectations,
            alternate,
            from,
            &mut preview_register,
        )?;
        Ok(PreviewOutcome {
            outcome: batch.outcome,
            diff: before.diff(document.project()),
            warnings: batch.warnings,
        })
    }

    fn apply_intent_inner(
        &mut self,
        plan: Option<&IntentSequence>,
        sequence: u32,
        actions: &[Action],
        expectations: &[IntentExpectation],
        from: f64,
        register: &mut Option<Register>,
    ) -> Result<BatchOutcome, EditError> {
        if actions
            .iter()
            .any(|action| matches!(action, Action::Undo | Action::Redo))
        {
            return Err(EditError::BatchUndoRedo);
        }
        let mut descs = Vec::new();
        let mut changed = false;
        let mut playhead = None;
        if let Some(plan) = plan {
            let id = self.apply_plan(plan)?;
            self.select_sequence(id)?;
            changed = true;
            descs.push(format!("sequence #{id}"));
        } else if self.project.active_id() != sequence {
            // A no-plan intent still names its target; otherwise it would
            // silently edit whichever sequence happened to be active.
            self.select_sequence(sequence)?;
            changed = true;
            descs.push(format!("sequence #{sequence}"));
        }
        if actions.is_empty() && expectations.is_empty() {
            return Ok(BatchOutcome {
                outcome: Outcome {
                    desc: descs.join(" · "),
                    changed,
                    playhead: None,
                },
                warnings: Vec::new(),
            });
        }

        let active = self.project.active_id();
        let anchor = frame_of(self.project.fps.as_ref(), from);
        let depth = self.depth();
        self.histories.get_mut(active).begin_batch();
        self.histories.get_mut(active).set_defer_annotations(true);
        let result = (|| -> Result<(), EditError> {
            for action in actions {
                let outcome = self.edit_action(action, from, register)?;
                changed |= outcome.changed;
                if let Some(frame) = outcome.playhead {
                    playhead = Some(frame);
                }
                descs.push(outcome.desc);
            }
            for expectation in expectations {
                self.histories.get_mut(active).add_annotation(
                    &mut self.project,
                    active,
                    AnnotationKind::Expectation {
                        expect: expectation.expect.clone(),
                    },
                    expectation.anchor.clone(),
                    anchor,
                )?;
                changed = true;
                descs.push("add expectation".to_string());
            }
            Ok(())
        })();
        self.histories.get_mut(active).set_defer_annotations(false);
        result?;
        self.project.validate()?;
        let added = self.depth().saturating_sub(depth);
        if added > 1 {
            let desc = format!("intent: {}", descs.join(" · "));
            self.histories
                .get_mut(active)
                .group_newest(added, desc.clone(), anchor)?;
            descs = vec![desc];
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
    }

    /// Run the intent's sequence step. A derive always creates a fresh copy,
    /// so its `force` flag (regeneration's gate) does not apply here.
    fn apply_plan(&mut self, plan: &IntentSequence) -> Result<u32, EditError> {
        match plan {
            IntentSequence::Create {
                name,
                fps,
                video,
                canvas,
                fit,
                preset,
                audio_source,
            } => {
                let video = canvas.map(|canvas| canvas.size()).or_else(|| video.clone());
                let id = self.add_sequence_with_fit(name.clone(), *fps, video, *preset, *fit)?;
                if let Some(source) = audio_source {
                    self.apply_audio_source(id, *source)?;
                }
                Ok(id)
            }
            IntentSequence::Derive {
                from,
                name,
                video,
                canvas,
                fit,
                fps,
                preset,
                audio_source,
                ..
            } => {
                let video = canvas.map(|canvas| canvas.size()).or_else(|| video.clone());
                let id =
                    self.derive_sequence_with_fit(*from, name.clone(), *fps, video, *preset, *fit)?;
                if let Some(source) = audio_source {
                    self.apply_audio_source(id, *source)?;
                }
                Ok(id)
            }
        }
    }

    /// Set a plan's sound source. The project setter records a derive
    /// override in the origin spec, so regeneration keeps it.
    fn apply_audio_source(&mut self, id: u32, source: AudioSource) -> Result<(), EditError> {
        self.project.set_audio_source(id, source)?;
        Ok(())
    }
}

/// Fold a primary and alternate batch into one outcome. The primary stays
/// active, so its playhead wins; warnings concatenate.
fn combine(primary: BatchOutcome, second: BatchOutcome) -> BatchOutcome {
    let mut descs = vec![primary.outcome.desc, second.outcome.desc];
    descs.retain(|desc| !desc.is_empty());
    let mut warnings = primary.warnings;
    warnings.extend(second.warnings);
    BatchOutcome {
        outcome: Outcome {
            desc: descs.join(" · "),
            changed: primary.outcome.changed || second.outcome.changed,
            // The primary is active again; an alternate frame belongs to a
            // different sequence rate and must not become the cursor.
            playhead: primary.outcome.playhead,
        },
        warnings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_primary_playhead_wins_over_the_alternate() {
        let primary = BatchOutcome {
            outcome: Outcome {
                desc: "primary".into(),
                changed: true,
                playhead: Some(10),
            },
            warnings: Vec::new(),
        };
        let alternate = BatchOutcome {
            outcome: Outcome {
                desc: "alternate".into(),
                changed: true,
                playhead: Some(99),
            },
            warnings: Vec::new(),
        };
        let combined = combine(primary, alternate);
        assert_eq!(
            combined.outcome.playhead,
            Some(10),
            "the primary is active, so its frame is the cursor"
        );
    }
}
