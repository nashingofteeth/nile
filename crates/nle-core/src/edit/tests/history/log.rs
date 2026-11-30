//! The read-only history log: newest applied first, then the redo stack.
//!
//! The stacks themselves stay private; these tests pin the derived snapshot's
//! order, state labels, descriptions, provenance and depth cap.

use super::*;
use crate::provenance::Actor;

fn apply(h: &mut History, p: &mut Project, batch: Batch, playhead: i64) -> String {
    let desc = batch.desc.clone();
    h.apply(p, batch, playhead).expect("edit applies");
    desc
}

#[test]
fn an_empty_stack_has_no_log() {
    assert!(History::default().log().is_empty());
}

#[test]
fn applied_entries_are_newest_first_and_redos_follow_in_redo_order() {
    let mut p = fixture();
    let mut h = History::default();

    let batch = split(&p, 4.0).unwrap();
    let first = apply(&mut h, &mut p, batch, 10);
    let batch = trim_in(&p, 1.0).unwrap();
    let second = apply(&mut h, &mut p, batch, 20);
    let batch = trim_out(&p, 1.5).unwrap();
    let third = apply(&mut h, &mut p, batch, 30);
    assert_eq!(h.depth(), 3);

    // Undo the newest two: the stack is [third, second] oldest first, so the
    // next redo (and the log's first redo row) is second, then third.
    h.undo(&mut p).unwrap();
    h.undo(&mut p).unwrap();

    let log = h.log();
    assert_eq!(log.len(), 3);
    assert_eq!(
        log.iter().map(|e| e.state).collect::<Vec<_>>(),
        [
            HistoryEntryState::Done,
            HistoryEntryState::Undone,
            HistoryEntryState::Undone,
        ]
    );
    assert_eq!(
        log.iter().map(|e| e.position).collect::<Vec<_>>(),
        [1, 1, 2],
        "positions restart within each stack"
    );
    assert_eq!(log[0].desc, first);
    assert_eq!(log[1].desc, second);
    assert_eq!(log[2].desc, third);
    assert_eq!(
        log.iter().map(|e| e.playhead).collect::<Vec<_>>(),
        [10, 20, 30]
    );

    // Redo moves the next entry (second) back to the applied half.
    h.redo(&mut p).unwrap();
    let log = h.log();
    assert_eq!(log.len(), 3);
    assert_eq!(log[0].desc, second);
    assert_eq!(log[0].state, HistoryEntryState::Done);
    assert_eq!(log[1].desc, first);
    assert_eq!(log[2].desc, third);
    assert_eq!(log[2].position, 1, "the next redo is position 1");
}

#[test]
fn a_group_shows_its_batch_description() {
    let mut p = fixture();
    let mut h = History::default();
    let batch = split(&p, 4.0).unwrap();
    apply(&mut h, &mut p, batch, 0);
    let batch = trim_in(&p, 1.0).unwrap();
    apply(&mut h, &mut p, batch, 0);
    h.group_newest(2, "batch: split + trim".into(), 42).unwrap();

    let log = h.log();
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].desc, "batch: split + trim");
    assert_eq!(log[0].playhead, 42);
    assert_eq!(log[0].state, HistoryEntryState::Done);
}

#[test]
fn provenance_survives_into_every_log_row() {
    let mut p = fixture();
    let mut h = History::default();
    h.set_actor(Actor::Analysis("detector".into()));
    let batch = split(&p, 4.0).unwrap();
    apply(&mut h, &mut p, batch, 5);

    let entry = &h.log()[0];
    assert_eq!(entry.provenance.actor, Actor::Analysis("detector".into()));
    assert!(entry.provenance.at > 0, "the time is recorded");

    // Undo/redo reuse the recorded change, so the actor does not become the
    // front-end that happened to replay it.
    h.set_actor(Actor::Human);
    h.undo(&mut p).unwrap();
    let entry = &h.log()[0];
    assert_eq!(entry.provenance.actor, Actor::Analysis("detector".into()));
    assert_eq!(entry.state, HistoryEntryState::Undone);
}

#[test]
fn the_log_and_restore_honour_the_depth_cap() {
    let mut p = fixture();
    let mut h = History::default();
    let batch = split(&p, 4.0).unwrap();
    apply(&mut h, &mut p, batch, 0);
    let change = h.state().done.pop().expect("one recorded change");

    let over = HistoryState {
        done: vec![change.clone(); MAX_HISTORY + 2],
        undone: vec![change; MAX_HISTORY + 3],
    };
    let restored = History::restore(over);
    let log = restored.log();
    assert_eq!(log.len(), MAX_HISTORY * 2, "each stack trims to the cap");
    assert_eq!(
        log.iter()
            .filter(|e| e.state == HistoryEntryState::Done)
            .count(),
        MAX_HISTORY
    );
    assert_eq!(
        log.iter()
            .filter(|e| e.state == HistoryEntryState::Undone)
            .count(),
        MAX_HISTORY
    );
    assert_eq!(log[0].state, HistoryEntryState::Done);
    assert_eq!(log[0].position, 1);
    assert_eq!(log[MAX_HISTORY].state, HistoryEntryState::Undone);
    assert_eq!(log[MAX_HISTORY].position, 1);
    assert_eq!(log[log.len() - 1].position, MAX_HISTORY);
}
