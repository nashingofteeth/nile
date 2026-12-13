//! Trimming through a one-sided fade: head, tail and a gap side.

use super::*;

/// A head fade's left side is black, so only the clip on the moved edge needs
/// to exist: `o` inside the fade shrinks it and gives the clip its head back.
#[test]
fn trimming_out_through_a_head_fade_needs_only_the_right_clip() {
    let mut p = clip_pair();
    let asset = p.media[0].id;
    p.timeline.video_track_mut().unwrap().segments = vec![crate::testing::clip(1, asset, 0, 4)];
    let mut h = History::default();
    let batch = add_transition(
        &p,
        0,
        0.0,
        TransitionKind::FadeBlack,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();

    let batch = trim_at_on(&p, 0, 0.5, true, false).expect("the right clip is a clip");
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    match &segs[..] {
        [Segment::Transition(t), Segment::Clip(c)] => {
            assert_eq!(t.dur, Seconds::new(1, 2), "the fade shrank");
            assert!(matches!(t.a, TransitionSource::Black));
            assert!(
                matches!(&t.b, TransitionSource::Clip { src_in, src_out, .. }
                    if *src_in == Seconds::from_integer(0)
                        && *src_out == Seconds::new(1, 2)),
                "{t:?}"
            );
            assert_eq!(
                c.asset_in,
                Seconds::new(1, 2),
                "the clip reclaimed its head"
            );
        }
        other => panic!("expected fade/clip, got {other:?}"),
    }
    assert_eq!(p.timeline.end(), Seconds::from_integer(4), "length holds");
}

/// The tail mirror: `i` inside a trailing fade only needs the left clip.
#[test]
fn trimming_in_through_a_tail_fade_needs_only_the_left_clip() {
    let mut p = clip_pair();
    let asset = p.media[0].id;
    p.timeline.video_track_mut().unwrap().segments = vec![crate::testing::clip(1, asset, 0, 4)];
    let mut h = History::default();
    let batch = add_transition(
        &p,
        0,
        4.0,
        TransitionKind::FadeBlack,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();

    let batch = trim_at_on(&p, 0, 3.5, false, false).expect("the left clip is a clip");
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    match &segs[..] {
        [Segment::Clip(c), Segment::Transition(t)] => {
            assert_eq!(t.dur, Seconds::new(1, 2), "the fade shrank");
            assert!(matches!(t.b, TransitionSource::Black));
            assert!(
                matches!(&t.a, TransitionSource::Clip { src_in, src_out, .. }
                    if *src_in == Seconds::new(7, 2)
                        && *src_out == Seconds::from_integer(4)),
                "{t:?}"
            );
            assert_eq!(c.asset_out, Seconds::new(7, 2), "the clip keeps its tail");
        }
        other => panic!("expected clip/fade, got {other:?}"),
    }
    assert_eq!(p.timeline.end(), Seconds::from_integer(4), "length holds");
}

/// A fade to a gap: `i` moves its left edge into the blend, so the black side
/// needs no clip at all (`b` stays `Black`).
#[test]
fn trimming_in_through_a_gap_side_fade_needs_only_the_left_clip() {
    let mut p = clip_pair();
    let asset = p.media[0].id;
    p.timeline.video_track_mut().unwrap().segments = vec![
        crate::testing::clip(1, asset, 0, 3),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(2),
        }),
    ];
    let mut h = History::default();
    let batch = add_transition(
        &p,
        0,
        3.0,
        TransitionKind::FadeBlack,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();

    let batch = trim_at_on(&p, 0, 2.5, false, false).expect("the left clip supplies the handle");
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    match &segs[..] {
        [Segment::Clip(c), Segment::Transition(t), Segment::Gap(g)] => {
            assert_eq!(t.dur, Seconds::new(1, 2), "the fade shrank");
            assert!(matches!(t.a, TransitionSource::Clip { .. }));
            assert!(
                matches!(t.b, TransitionSource::Black),
                "the gap stays black"
            );
            assert_eq!(c.asset_out, Seconds::new(5, 2));
            assert_eq!(g.duration, Seconds::from_integer(2), "the gap is untouched");
        }
        other => panic!("expected clip/fade/gap, got {other:?}"),
    }
    assert_eq!(p.timeline.end(), Seconds::from_integer(5), "length holds");
}
