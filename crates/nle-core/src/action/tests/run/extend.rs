//! Extend actions: moving an edge through the catalog.

use super::*;

#[test]
fn extend_moves_an_edge_under_the_same_rules_as_the_tui() {
    let mut p = fixture();
    let mut reg = None;
    run(
        &mut p,
        &mut reg,
        &Action::Extend {
            track: 0,
            target: Target::Clip(1),
            edge: Edge::Out,
            to: 5.0,
            ripple: false,
        },
    )
    .unwrap();
    // The tail grew into the gap; the gap shrank to keep the length.
    let segs = &p.timeline.video_track().unwrap().segments;
    assert!(matches!(segs[1], Segment::Clip(Clip { id: 1, .. })));
    assert_eq!(
        crate::extend::clip_span(&p, 1, 0),
        Some((1.0, 5.0)),
        "{segs:?}"
    );
}
