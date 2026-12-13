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

/// A fade that consumed its whole clip has no clip segment left to trim
/// against: the trim refuses with the actionable `TransitionOnlySpan`, not
/// the misleading black-side `NoClipSide`. Both orientations are covered.
#[test]
fn a_full_fade_refuses_a_trim_through_its_span() {
    let project = |head: bool| {
        let mut p = clip_pair();
        let asset = p.media[0].id;
        let clip = crate::testing::clip(1, asset, 0, 2);
        if head {
            p.timeline.video_track_mut().unwrap().segments = vec![
                Segment::Gap(Gap {
                    duration: Seconds::from_integer(1),
                }),
                clip,
            ];
            let batch = add_transition(
                &p,
                0,
                1.0,
                TransitionKind::FadeBlack,
                Seconds::from_integer(2),
            )
            .unwrap();
            History::default().apply(&mut p, batch, 0).unwrap();
            assert!(matches!(
                &p.timeline.video_track().unwrap().segments[..],
                [Segment::Gap(_), Segment::Transition(_)]
            ));
        } else {
            p.timeline.video_track_mut().unwrap().segments = vec![clip];
            let batch = add_transition(
                &p,
                0,
                2.0,
                TransitionKind::FadeBlack,
                Seconds::from_integer(2),
            )
            .unwrap();
            History::default().apply(&mut p, batch, 0).unwrap();
            assert!(matches!(
                &p.timeline.video_track().unwrap().segments[..],
                [Segment::Transition(_)]
            ));
        }
        p
    };

    for head in [false, true] {
        let p = project(head);
        let at = if head { 2.0 } else { 1.0 };
        for out in [false, true] {
            let err = trim_at_on(&p, 0, at, out, false)
                .expect_err("the whole span is the fade, not a clip");
            assert!(
                matches!(err, EditError::TransitionOnlySpan),
                "head={head} out={out}: {err}"
            );
        }
    }
}

/// The retime path refuses too, but an unchanged duration is still the model
/// no-op (no playhead, no history).
#[test]
fn a_full_fade_refuses_a_retime() {
    let mut p = clip_pair();
    let asset = p.media[0].id;
    p.timeline.video_track_mut().unwrap().segments = vec![crate::testing::clip(1, asset, 0, 2)];
    let batch = add_transition(
        &p,
        0,
        2.0,
        TransitionKind::FadeBlack,
        Seconds::from_integer(2),
    )
    .unwrap();
    History::default().apply(&mut p, batch, 0).unwrap();

    let err = retime_transition_on(&p, 0, 1.0, Seconds::from_integer(1))
        .expect_err("no clip left to scale the sides against");
    assert!(matches!(err, EditError::TransitionOnlySpan), "{err}");
    assert_eq!(
        retime_transition_on(&p, 0, 1.0, Seconds::from_integer(2)).unwrap(),
        None,
        "asking for the same length stays a no-op"
    );
}

/// `dd` on a transition-only span restores the clip it consumed (fresh id,
/// same source, effects and rate) rather than discarding the only copy of the
/// material; one undo brings the fade back exactly.
#[test]
fn deleting_a_full_fade_restores_the_clip_it_consumed() {
    let mut p = clip_pair();
    let asset = p.media[0].id;
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 1,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(4),
        speed: Seconds::from_integer(2),
        effects: vec![crate::timeline::Effect::Eq {
            brightness: 0.2,
            contrast: 1.0,
            saturation: 1.0,
        }],
    })];
    let mut h = History::default();
    let batch = add_transition(
        &p,
        0,
        2.0,
        TransitionKind::FadeBlack,
        Seconds::from_integer(2),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let before = p.clone();
    let transition_id = match &p.timeline.video_track().unwrap().segments[..] {
        [Segment::Transition(t)] => t.id,
        other => panic!("expected a transition-only span, got {other:?}"),
    };

    let batch = delete_under_on(&p, 0, 1.0).expect("dd on the span is a restore");
    h.apply(&mut p, batch, 0).unwrap();
    let tr = p.timeline.video_track().unwrap();
    let [Segment::Clip(c)] = &tr.segments[..] else {
        panic!("the consumed clip is back, got {:?}", tr.segments)
    };
    assert_ne!(c.id, transition_id, "the restored clip gets a fresh id");
    assert_eq!(c.asset_in, Seconds::from_integer(0));
    assert_eq!(c.asset_out, Seconds::from_integer(4));
    assert_eq!(
        c.speed,
        Seconds::from_integer(2),
        "the side's rate survives"
    );
    assert_eq!(c.duration(), Seconds::from_integer(2), "same timeline span");
    assert_eq!(c.effects.len(), 1, "the side's effects copy survives");
    assert_eq!(
        p.timeline.end(),
        Seconds::from_integer(2),
        "length unchanged"
    );

    h.undo(&mut p).unwrap();
    assert_eq!(
        without_revision(&p),
        without_revision(&before),
        "undo restores the transition exactly"
    );
}

/// The head mirror: a consumed clip after a gap comes back in front of it.
#[test]
fn deleting_a_full_head_fade_restores_the_clip_after_the_gap() {
    let mut p = clip_pair();
    let asset = p.media[0].id;
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        crate::testing::clip(1, asset, 0, 2),
    ];
    let mut h = History::default();
    let batch = add_transition(
        &p,
        0,
        1.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(2),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let before = p.clone();

    let batch = delete_under_on(&p, 0, 2.0).expect("dd on the span is a restore");
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    let [Segment::Gap(g), Segment::Clip(c)] = &segs[..] else {
        panic!("expected gap/clip, got {segs:?}")
    };
    assert_eq!(g.duration, Seconds::from_integer(1), "the gap stays put");
    assert_eq!(c.asset_in, Seconds::from_integer(0));
    assert_eq!(c.asset_out, Seconds::from_integer(2));
    assert_eq!(p.timeline.end(), Seconds::from_integer(3));

    h.undo(&mut p).unwrap();
    assert_eq!(without_revision(&p), without_revision(&before));
}

/// A clip already fading at one edge cannot also be consumed whole by a fade
/// at the other: that would leave two adjacent transition-only spans with no
/// clip between them. Both orientations are pinned (the stage-3 commit
/// claimed the refusal but no test held it).
#[test]
fn a_clip_already_fading_at_its_far_edge_refuses_a_full_fade() {
    // Tail-side: [fade][clip] then consume the clip's tail.
    let mut p = clip_pair();
    let asset = p.media[0].id;
    p.timeline.video_track_mut().unwrap().segments = vec![crate::testing::clip(1, asset, 0, 3)];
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
    assert!(matches!(
        add_transition(
            &p,
            0,
            3.0,
            TransitionKind::FadeBlack,
            Seconds::from_integer(2)
        ),
        Err(EditError::TooShort)
    ));

    // Head-side mirror: [clip][fade] then consume the clip's head.
    let mut p = clip_pair();
    p.timeline.video_track_mut().unwrap().segments = vec![crate::testing::clip(1, asset, 0, 3)];
    let mut h = History::default();
    let batch = add_transition(
        &p,
        0,
        3.0,
        TransitionKind::FadeBlack,
        Seconds::from_integer(2),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert!(matches!(
        add_transition(
            &p,
            0,
            0.0,
            TransitionKind::FadeBlack,
            Seconds::from_integer(1)
        ),
        Err(EditError::TooShort)
    ));
}
