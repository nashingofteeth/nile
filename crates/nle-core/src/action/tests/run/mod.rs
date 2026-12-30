//! Unit tests for the action executor, split by action family.
//!
//! Fixtures and helpers live in the parent test module; each child reaches
//! them and the catalog through `use super::*`.

use super::*;

mod adjustment;
mod annotation;
mod clip;
mod clip_linked;
mod effect;
mod extend;
mod linked_gap_trim;
mod linked_right_audio;
mod linked_speed;
mod linked_transition;
mod linked_unlinked_speed;
mod purge;
mod replace;
mod replace_owner;
mod speed;
mod sync;
mod sync_blend;
mod sync_stale;
mod sync_trim;
mod targeting;
mod text;
mod tracks;
mod transition;

#[test]
fn every_sample_action_dispatches() {
    for action in crate::action::sample_actions() {
        let mut project = crate::Project::new();
        let mut history = History::default();
        let mut register = None;
        let _ = run_action(&mut project, &mut history, &mut register, &action, 0.0);
    }
}
