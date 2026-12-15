use super::*;
use crate::time::Seconds;
use crate::timeline::{Transition, TransitionKind, TransitionSource};

#[test]
fn blend_edge_move_refuses_a_hostile_side_rate() {
    let big = 10_000_000_000_000_000i64;
    let blend = Transition {
        id: 1,
        dur: Seconds::new(1, big - 1),
        kind: TransitionKind::Dissolve,
        a: TransitionSource::Clip {
            asset: 1,
            src_in: Seconds::new(1, big),
            src_out: Seconds::new(big - 1, big),
            effects: Vec::new(),
        },
        b: TransitionSource::Black,
    };
    let result = crate::edit::transitions::move_blend_edge(
        &blend,
        Seconds::from_integer(0),
        Seconds::new(1, 30),
        Seconds::from_integer(1),
        true,
    );
    assert!(
        matches!(result, Err(EditError::TooLong(_))),
        "an overflowing side rate must be a typed refusal"
    );
}
