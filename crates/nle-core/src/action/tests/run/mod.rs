//! Unit tests for the action executor, split by action family.
//!
//! Fixtures and helpers live in the parent test module; each child reaches
//! them and the catalog through `use super::*`.

use super::*;

mod adjustment;
mod annotation;
mod clip;
mod clip_lift;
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

#[test]
fn plain_paste_refuses_a_range_register() {
    let mut p = fixture();
    let mut reg = None;
    let mut h = History::default();
    let _ = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::DeleteRange {
            track: 0,
            start: 0,
            end: 1,
            ripple: true,
        },
        0.0,
    )
    .unwrap();
    let _ = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::YankRange {
            track: 0,
            start: 0,
            end: 1,
        },
        0.0,
    )
    .unwrap();
    assert_eq!(reg.as_ref().map(|r| r.entries.len()), Some(2));
    let mut h = History::default();
    let err = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Paste {
            track: 0,
            at: 0.0,
            ripple: false,
            segment: None,
        },
        0.0,
    )
    .unwrap_err();
    assert!(matches!(err, EditError::RangeRegister), "{err:?}");
}
