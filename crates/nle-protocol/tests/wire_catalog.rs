//! The action catalog on the wire: every `Action::slot` survives encoding as
//! `action.apply`, including undo/redo and a transition.

mod common;

use common::{Fake, exchange};
use nle_core::{Action, Seconds, TransitionKind, TransitionLen};
use nle_protocol::{Call, Reply};

#[test]
fn every_action_slot_walks_the_protocol() {
    let actions = nle_core::action::sample_actions();
    assert_eq!(actions.len(), nle_core::action::SLOTS);
    for (slot, action) in actions.into_iter().enumerate() {
        assert_eq!(action.slot(), slot, "samples follow Action::slot");
        let call = Call::ActionApply {
            base_revision: 0,
            actions: vec![action],
            from: None,
        };
        let params = call.params().expect("encode");
        assert_eq!(Call::decode(call.method(), params).expect("decode"), call);
        let (reply, _) = exchange(&mut Fake::new(0), call.clone());
        assert!(matches!(reply, Ok(Reply::Outcome(_))), "slot {slot}");
    }
}

#[test]
fn undo_and_redo_are_accepted_as_apply_actions() {
    for action in [Action::Undo, Action::Redo] {
        let call = Call::ActionApply {
            base_revision: 1,
            actions: vec![action],
            from: None,
        };
        let params = call.params().expect("params");
        assert_eq!(Call::decode(call.method(), params).expect("decode"), call);
    }
}

#[test]
fn catalog_actions_survive_the_call_encoding() {
    let call = Call::ActionApply {
        base_revision: 3,
        actions: vec![Action::SetSpeed {
            track: 0,
            clip: 2,
            rate: Seconds::new(30000, 1001),
        }],
        from: Some(Seconds::new(1, 2)),
    };
    let params = call.params().expect("params");
    assert_eq!(params["actions"][0]["rate"], "30000/1001");
    assert_eq!(params["from"], "1/2");
    assert_eq!(Call::decode(call.method(), params).expect("decode"), call);
}

#[test]
fn a_transition_action_crosses_the_wire() {
    let call = Call::ActionApply {
        base_revision: 0,
        actions: vec![Action::Transition {
            track: 0,
            at: 4.0,
            kind: Some(TransitionKind::Dissolve),
            len: Some(TransitionLen::Frames(12)),
        }],
        from: None,
    };
    let params = call.params().expect("params");
    assert_eq!(Call::decode(call.method(), params).expect("decode"), call);
}
