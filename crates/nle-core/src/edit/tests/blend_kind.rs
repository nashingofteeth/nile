//! In-place transition-kind edits: identity, sides, rates, effects and owners.

use super::*;
use crate::timeline::{Effect, Rgb};

#[test]
fn set_transition_kind_on_preserves_sides_rates_effects_and_owner() {
    let mut p = clip_pair();
    let asset = p.media[0].id;
    // A 2 s, 2x clip with an effect, consumed whole by a 2 s fade: a
    // transition-only span whose side owns clip #1.
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 1,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(4),
        speed: Seconds::from_integer(2),
        effects: vec![Effect::eq(0.2, 1.0, 1.0)],
        link: None,
    })];
    let mut h = History::default();
    let batch = add_transition_on(
        &p,
        0,
        2.0,
        TransitionKind::FadeBlack,
        Seconds::from_integer(2),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let before = match &p.timeline.video_track().unwrap().segments[0] {
        Segment::Transition(t) => t.clone(),
        other => panic!("expected transition-only span, got {other:?}"),
    };
    assert!(matches!(
        before.a,
        TransitionSource::Clip { owner: Some(1), .. }
    ));
    assert_eq!(side_rate(&p, 0, true), Seconds::from_integer(2));

    let kind = TransitionKind::Dip {
        color: Rgb {
            r: 0x12,
            g: 0xab,
            b: 0xff,
        },
    };
    let batch = set_transition_kind_on(&p, 0, 2.0, kind)
        .unwrap()
        .expect("a kind change");
    assert!(batch.desc.contains("change transition #"), "{}", batch.desc);
    assert!(batch.desc.contains("dip #12abff"), "{}", batch.desc);
    h.apply(&mut p, batch, 0).unwrap();
    let after = match &p.timeline.video_track().unwrap().segments[0] {
        Segment::Transition(t) => t.clone(),
        other => panic!("expected transition-only span, got {other:?}"),
    };
    assert_eq!(
        after,
        Transition {
            kind,
            ..before.clone()
        },
        "kind changes while id, sides, effects, owner, rate and duration stay"
    );
    assert_eq!(side_rate(&p, 0, true), Seconds::from_integer(2));
    assert!(set_transition_kind_on(&p, 0, 2.0, kind).unwrap().is_none());

    // Kind-only edits work on a transition-only span; retiming still refuses.
    assert!(matches!(
        retime_transition_on(&p, 0, 2.0, Seconds::from_integer(1)),
        Err(EditError::TransitionOnlySpan)
    ));

    h.undo(&mut p).unwrap();
    let undone = match &p.timeline.video_track().unwrap().segments[0] {
        Segment::Transition(t) => t.clone(),
        other => panic!("expected transition-only span, got {other:?}"),
    };
    assert_eq!(undone, before);
}
