//! `history.list`: a per-sequence read that must not touch the model.

use super::*;
use nle_core::{Action, HistoryEntryState};
use nle_protocol::{Call, INVALID_PARAMS, Reply};

fn record_a_change(h: &mut ServeHandler) -> String {
    let action = Action::TrackAdd {
        kind: nle_core::timeline::TrackKind::Video,
    };
    let outcome = h
        .session
        .apply_action(&action, 0.0)
        .expect("the track add records");
    outcome.desc
}

#[test]
fn history_list_reports_the_active_stack_without_writing() {
    let mut h = handler();
    let desc = record_a_change(&mut h);
    let revision = h.session.revision();
    let depth = h.session.depth();
    h.events.clear();

    let reply = h
        .handle(&Call::HistoryList { sequence: None })
        .expect("history is a read");
    let Reply::History(list) = reply else {
        panic!("expected a history reply");
    };
    assert_eq!(list.sequence, 1);
    assert_eq!(list.depth, depth as u64);
    assert_eq!(list.entries.len(), depth);
    assert_eq!(list.entries[0].state, HistoryEntryState::Done);
    assert_eq!(list.entries[0].position, 1);
    assert_eq!(list.entries[0].desc, desc);
    assert_eq!(
        list.entries[0].provenance.actor,
        nle_core::Actor::Human,
        "the server keeps the recorded actor"
    );
    assert_eq!(h.session.revision(), revision, "no revision bump");
    assert!(h.events.is_empty(), "a read emits no event");
}

#[test]
fn history_list_an_unknown_sequence_is_invalid_params() {
    let h = handler();
    let error = h
        .history_list(Some(99))
        .expect_err("an unknown sequence must refuse");
    assert_eq!(error.code, INVALID_PARAMS);
    assert!(error.message.contains("sequence #99"), "{error:?}");
}

#[test]
fn history_list_is_per_sequence() {
    let mut h = handler();
    record_a_change(&mut h);
    h.session
        .add_sequence_with_fit("Second", None, None, None, None)
        .expect("add a sequence");
    h.session.select_sequence(2).expect("switch");

    let second = h.history_list(Some(2)).expect("second stack");
    let Reply::History(second) = second else {
        panic!("expected a history reply");
    };
    assert_eq!(second.sequence, 2);
    assert!(second.entries.is_empty(), "a new sequence starts empty");

    // The first sequence keeps its entry even while the second is active.
    let first = h.history_list(Some(1)).expect("first stack");
    let Reply::History(first) = first else {
        panic!("expected a history reply");
    };
    assert_eq!(first.entries.len(), 1);
}
