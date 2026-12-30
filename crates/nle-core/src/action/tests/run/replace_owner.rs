use crate::edit::{EditError, History};
use crate::timeline::{Segment, Transition, TransitionKind, TransitionSource};

use super::*;

#[test]
fn replace_range_refuses_a_transition_only_span_left_without_owner() {
    let mut p = fixture();
    let a = p.media[0].id;
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Transition(Transition {
            id: 2,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::FadeBlack,
            a: TransitionSource::Black,
            b: TransitionSource::Clip {
                asset: a,
                src_in: Seconds::from_integer(0),
                src_out: Seconds::from_integer(1),
                effects: Vec::new(),
                owner: None,
            },
        }),
        crate::testing::clip(1, a, 1, 4),
    ];
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let before = p.clone();
    let mut h = History::default();
    let err = run_action(
        &mut p,
        &mut h,
        &mut None,
        &Action::ReplaceRange {
            track: 0,
            start: 1.0,
            end: 4.0,
            segments: Vec::new(),
        },
        0.0,
    )
    .unwrap_err();
    assert!(matches!(err, EditError::Transition), "{err}");
    assert_eq!(p, before, "the fade and its neighbour are untouched");
    assert_eq!(h.depth(), 0, "no history entry for the refusal");
}
