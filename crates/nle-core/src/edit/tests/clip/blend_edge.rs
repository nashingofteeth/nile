//! Inserts and pastes at a trailing or leading black-sided fade edge.

use super::*;

fn trailing_fade_project() -> Project {
    let mut p = clip_pair(); // [clip1 0..3][clip2 0..3]
    let mut h = History::default();
    let batch = add_transition_on(
        &p,
        0,
        6.0,
        TransitionKind::FadeBlack,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    p
}

fn payload_clip(p: &Project, in_: i64, out: i64) -> Segment {
    Segment::Clip(Clip {
        id: 0,
        asset: p.media[0].id,
        asset_in: Seconds::from_integer(in_),
        asset_out: Seconds::from_integer(out),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })
}

fn preroll_clip(p: &Project) -> Segment {
    payload_clip(p, 4, 5)
}

#[test]
fn insert_at_a_trailing_fade_end_reanchors_its_b_side() {
    let mut p = trailing_fade_project();
    let payload = payload_clip(&p, 4, 5);
    let mut h = History::default();
    let batch = insert_segments_on(&p, 0, 6.0, &[payload]).expect("pre-roll exists");
    h.apply(&mut p, batch, 0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 4, "{segs:?}");
    let Segment::Transition(blend) = &segs[2] else {
        panic!("trailing fade stays before the payload: {segs:?}")
    };
    let Segment::Clip(right) = &segs[3] else {
        panic!("payload clip after the blend: {segs:?}")
    };
    let TransitionSource::Clip {
        src_in, src_out, ..
    } = &blend.b
    else {
        panic!("b side re-anchored to the payload: {blend:?}")
    };
    assert_eq!(
        (*src_in, *src_out, right.asset_in),
        (
            Seconds::from_integer(3),
            Seconds::from_integer(4),
            Seconds::from_integer(4)
        )
    );
    assert_eq!(p.timeline.end(), Seconds::from_integer(7));
    h.undo(&mut p).unwrap();
    assert!(matches!(
        p.timeline.video_track().unwrap().segments.last(),
        Some(Segment::Transition(t)) if matches!(t.b, TransitionSource::Black)
    ));
}

#[test]
fn insert_at_a_trailing_fade_end_refuses_without_preroll() {
    let p = trailing_fade_project();
    let before = p.clone();
    let payload = payload_clip(&p, 0, 1);
    assert!(matches!(
        insert_segments_on(&p, 0, 6.0, &[payload]),
        Err(EditError::BlendNoHandle { .. })
    ));
    assert_eq!(p, before, "refused insert plans no mutation");
}

#[test]
fn insert_gap_at_a_trailing_fade_end_keeps_black_side() {
    let mut p = trailing_fade_project();
    let mut h = History::default();
    let gap = Segment::Gap(Gap {
        duration: Seconds::from_integer(1),
    });
    let batch = insert_segments_on(&p, 0, 6.0, &[gap]).expect("gap needs no handle");
    h.apply(&mut p, batch, 0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let segs = &p.timeline.video_track().unwrap().segments;
    assert!(matches!(segs[2], Segment::Transition(_)));
    assert!(matches!(&segs[3], Segment::Gap(_)), "{segs:?}");
}

#[test]
fn insert_at_an_owned_trailing_fade_end_refuses() {
    let mut p = clip_pair();
    let asset = p.media[0].id;
    p.timeline.video_track_mut().unwrap().segments = vec![crate::testing::clip(1, asset, 0, 2)];
    let payload = payload_clip(&p, 4, 5);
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
    assert!(matches!(
        insert_segments_on(&p, 0, 2.0, &[payload]),
        Err(EditError::TransitionOnlySpan)
    ));
}

#[test]
fn insert_at_a_black_to_clip_fade_far_edge_reanchors_its_b_side() {
    let mut p = clip_pair();
    let asset = p.media[0].id;
    p.timeline.video_track_mut().unwrap().segments = vec![crate::testing::clip(1, asset, 0, 4)];
    let mut h = History::default();
    let batch = add_transition_on(
        &p,
        0,
        0.0,
        TransitionKind::FadeBlack,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let payload = payload_clip(&p, 4, 5);
    let batch = insert_segments_on(&p, 0, 1.0, &[payload]).expect("pre-roll exists");
    h.apply(&mut p, batch, 0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 3, "{segs:?}");
    let Segment::Transition(blend) = &segs[0] else {
        panic!("head fade stays before the payload: {segs:?}")
    };
    assert!(matches!(blend.a, TransitionSource::Black));
    assert!(matches!(&blend.b, TransitionSource::Clip { .. }));
    assert!(matches!(&segs[1], Segment::Clip(c) if c.asset_in == Seconds::from_integer(4)));
}

#[test]
fn ripple_paste_at_a_trailing_fade_end_reanchors_its_b_side() {
    let mut p = trailing_fade_project();
    let payload = preroll_clip(&p);
    let mut h = History::default();
    let batch = paste_ripple(&p, &payload, 6.0).expect("pre-roll exists");
    h.apply(&mut p, batch, 0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 4, "{segs:?}");
    let Segment::Transition(blend) = &segs[2] else {
        panic!("trailing fade stays before the payload: {segs:?}")
    };
    assert!(matches!(&blend.b, TransitionSource::Clip { .. }));
    assert!(matches!(&segs[3], Segment::Clip(c) if c.asset_in == Seconds::from_integer(4)));
}

#[test]
fn overwrite_paste_at_a_trailing_fade_end_reanchors_its_b_side() {
    let mut p = trailing_fade_project();
    let payload = preroll_clip(&p);
    let mut h = History::default();
    let batch = paste(&p, &payload, 6.0).expect("pre-roll exists");
    h.apply(&mut p, batch, 0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 4, "{segs:?}");
    let Segment::Transition(blend) = &segs[2] else {
        panic!("trailing fade stays before the payload: {segs:?}")
    };
    assert!(matches!(&blend.b, TransitionSource::Clip { .. }));
}

fn owned_black_to_clip_fade_project() -> Project {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    let clip = |id, in_, out| {
        Segment::Clip(Clip {
            id,
            asset: a,
            asset_in: Seconds::from_integer(in_),
            asset_out: Seconds::from_integer(out),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Gap(Gap {
            duration: Seconds::from_integer(3),
        }),
        clip(2, 0, 2),
        clip(3, 0, 2),
    ];
    let mut h = History::default();
    let batch = add_transition_on(
        &p,
        0,
        3.0,
        TransitionKind::FadeBlack,
        Seconds::from_integer(2),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let Segment::Transition(owned) = &p.timeline.video_track().unwrap().segments[1] else {
        panic!("owned fade span expected")
    };
    assert_eq!(owned.b.owner(), Some(2));
    p
}

#[test]
fn owned_black_to_clip_far_edge_insert_and_pastes_refuse_keeping_owner() {
    let p = owned_black_to_clip_fade_project();
    let before = p.clone();
    let payload = preroll_clip(&p);
    let errs = [
        insert_segments_on(&p, 0, 5.0, std::slice::from_ref(&payload)),
        paste_ripple(&p, &payload, 5.0),
        paste(&p, &payload, 5.0),
    ];
    for result in errs {
        assert!(
            matches!(result, Err(EditError::TransitionOnlySpan)),
            "{result:?}"
        );
    }
    assert_eq!(p, before, "refusals do not mutate or drop ownership");
    let Segment::Transition(owned) = &p.timeline.video_track().unwrap().segments[1] else {
        panic!("owned fade span expected")
    };
    assert_eq!(owned.b.owner(), Some(2));
}

#[test]
fn owned_fade_start_edge_insert_refuses_keeping_owner() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    let clip = |id, in_, out| {
        Segment::Clip(Clip {
            id,
            asset: a,
            asset_in: Seconds::from_integer(in_),
            asset_out: Seconds::from_integer(out),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    p.timeline.video_track_mut().unwrap().segments = vec![clip(2, 0, 2), clip(3, 0, 2)];
    let mut h = History::default();
    let batch = add_transition_on(
        &p,
        0,
        0.0,
        TransitionKind::FadeBlack,
        Seconds::from_integer(2),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let before = p.clone();
    let payload = preroll_clip(&p);
    let err = insert_segments_on(&p, 0, 0.0, std::slice::from_ref(&payload)).unwrap_err();
    assert!(matches!(err, EditError::TransitionOnlySpan), "{err}");
    assert_eq!(p, before);
    let Segment::Transition(owned) = &p.timeline.video_track().unwrap().segments[0] else {
        panic!("owned fade span expected")
    };
    assert_eq!(owned.b.owner(), Some(2));
}
