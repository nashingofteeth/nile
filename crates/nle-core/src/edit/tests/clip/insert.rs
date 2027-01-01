//! Inserting whole segments (the visual-paste `P` shape) and gap inserts.

use super::*;

#[test]
fn insert_splits_a_clip_at_the_playhead() {
    let mut p = fixture();
    let a = p.media[0].id;
    let payload = Segment::Clip(Clip {
        id: 0,
        asset: a,
        asset_in: Seconds::from_integer(4),
        asset_out: Seconds::from_integer(5),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    });
    let mut h = History::default();
    let batch = insert_segments_on(&p, 0, 0.5, &[payload]).unwrap();
    h.apply(&mut p, batch, 0).unwrap();

    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 5, "{segs:?}");
    assert!(matches!(
        &segs[0],
        Segment::Clip(c) if c.id == 1
            && c.asset_in == Seconds::from_integer(1)
            && c.asset_out == Seconds::new(3, 2)
    ));
    assert!(matches!(
        &segs[1],
        Segment::Clip(c) if c.asset_in == Seconds::from_integer(4)
    ));
    assert!(matches!(
        &segs[2],
        Segment::Clip(c) if c.asset_in == Seconds::new(3, 2)
            && c.asset_out == Seconds::from_integer(3)
    ));
    assert_eq!(
        p.timeline.video_track().unwrap().end(),
        Seconds::from_integer(6)
    );
    assert_eq!(clip_ids(&p), vec![1, 3, 4, 2], "fresh right/payload ids");

    h.undo(&mut p).unwrap();
    assert_eq!(p.timeline.video_track().unwrap().segments.len(), 3);
}

#[test]
fn a_spent_last_id_is_never_reused_by_a_second_allocation() {
    // The payload spends `u32::MAX - 1`, the last assignable id; the split
    // right half then has no successor. Refuse the whole batch rather than
    // alias the last id.
    let last = u32::MAX - 1;
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let (asset, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
        last - 1,
        asset,
        Seconds::from_integer(0),
        Seconds::from_integer(4),
    ))];
    let payload = Segment::Clip(Clip::new(
        0,
        asset,
        Seconds::from_integer(4),
        Seconds::from_integer(5),
    ));
    let before = p.clone();
    let err = insert_segments_on(&p, 0, 1.0, &[payload]).unwrap_err();
    assert!(matches!(
        err,
        EditError::Project(ProjectError::IdExhausted("clip", id)) if id == last
    ));
    assert_eq!(p, before, "the planner mutated nothing");
}

#[test]
fn insert_splits_a_gap_at_the_playhead() {
    let mut p = fixture();
    let a = p.media[0].id;
    let payload = Segment::Clip(Clip {
        id: 0,
        asset: a,
        asset_in: Seconds::from_integer(4),
        asset_out: Seconds::from_integer(5),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    });
    let mut h = History::default();
    let batch = insert_segments_on(&p, 0, 2.5, &[payload]).unwrap();
    h.apply(&mut p, batch, 0).unwrap();

    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 5, "{segs:?}");
    assert!(matches!(&segs[1], Segment::Gap(g) if g.duration == Seconds::new(1, 2)));
    assert!(matches!(&segs[3], Segment::Gap(g) if g.duration == Seconds::new(1, 2)));
    assert_eq!(
        p.timeline.video_track().unwrap().end(),
        Seconds::from_integer(6)
    );
}

#[test]
fn insert_into_a_gap_coalesces_gap_edges() {
    let mut p = fixture();
    let payload = Segment::Gap(Gap {
        duration: Seconds::from_integer(1),
    });
    let mut h = History::default();
    let batch = insert_segments_on(&p, 0, 2.5, &[payload]).unwrap();
    h.apply(&mut p, batch, 0).unwrap();

    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(
        segs.len(),
        3,
        "the split gap and pasted gap become one: {segs:?}"
    );
    assert!(matches!(&segs[1], Segment::Gap(g) if g.duration == Seconds::from_integer(2)));
    assert_eq!(
        p.timeline.video_track().unwrap().end(),
        Seconds::from_integer(6)
    );
}

#[test]
fn insert_at_a_cut_coalesces_boundary_gaps() {
    let mut p = fixture(); // [clip 1][gap 1][clip 2]

    // A gap payload before the existing gap folds into it.
    let batch = insert_segments_on(
        &p,
        0,
        2.0,
        &[Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        })],
    )
    .unwrap();
    let mut h = History::default();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 3, "{segs:?}");
    assert!(matches!(&segs[1], Segment::Gap(g) if g.duration == Seconds::from_integer(2)));

    // A payload ending in a gap folds into the gap after the cut too.
    let mut p = fixture();
    let payload = Segment::Clip(Clip {
        id: 0,
        asset: p.media[0].id,
        asset_in: Seconds::from_integer(4),
        asset_out: Seconds::from_integer(5),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    });
    let gap = Segment::Gap(Gap {
        duration: Seconds::from_integer(1),
    });
    let batch = insert_segments_on(&p, 0, 2.0, &[payload, gap]).unwrap();
    let mut h = History::default();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 4, "{segs:?}");
    assert!(matches!(&segs[2], Segment::Gap(g) if g.duration == Seconds::from_integer(2)));
}

/// A range landing at a blend's start makes its last clip the blend's new
/// outgoing neighbour; the `a` side must take that clip's post-roll, or the
/// blend jumps to the old neighbour's source.
#[test]
fn range_insert_at_a_blend_start_reanchors_the_a_side() {
    let mut p = clip_pair(); // [1 src 0..3][2 src 0..3]
    let mut h = History::default();
    let batch = add_transition_on(
        &p,
        0,
        3.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let asset = p.media[0].id;
    let payload = Segment::Clip(Clip {
        id: 0,
        asset,
        asset_in: Seconds::from_integer(4),
        asset_out: Seconds::from_integer(6),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    });

    let batch = insert_segments_on(&p, 0, 2.0, &[payload]).expect("a post-roll exists");
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    let Segment::Transition(blend) = &segs[2] else {
        panic!("the blend follows the inserted clip: {segs:?}")
    };
    let Segment::Clip(left) = &segs[1] else {
        panic!("the payload is the blend's new left neighbour: {segs:?}")
    };
    let TransitionSource::Clip {
        src_in, src_out, ..
    } = &blend.a
    else {
        panic!("the blend kept its clip side: {blend:?}")
    };
    assert_eq!(
        (left.asset_out, *src_in, *src_out),
        (
            Seconds::from_integer(6),
            Seconds::from_integer(6),
            Seconds::from_integer(7)
        ),
        "the a side takes the payload's post-roll: {segs:?}"
    );
}

/// The far-edge mirror: the payload's first clip supplies the blend's `b`
/// pre-roll, so the blend does not keep pointing at the overwritten neighbour.
#[test]
fn range_insert_at_a_blend_far_edge_reanchors_the_b_side() {
    let mut p = clip_pair();
    let mut h = History::default();
    let batch = add_transition_on(
        &p,
        0,
        3.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let asset = p.media[0].id;
    let payload = Segment::Clip(Clip {
        id: 0,
        asset,
        asset_in: Seconds::from_integer(4),
        asset_out: Seconds::from_integer(6),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    });

    let batch = insert_segments_on(&p, 0, 3.0, &[payload]).expect("a pre-roll exists");
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    let Segment::Transition(blend) = &segs[1] else {
        panic!("the blend stays before the payload: {segs:?}")
    };
    let Segment::Clip(right) = &segs[2] else {
        panic!("the payload is the blend's new right neighbour: {segs:?}")
    };
    let TransitionSource::Clip {
        src_in, src_out, ..
    } = &blend.b
    else {
        panic!("the blend kept its clip side: {blend:?}")
    };
    assert_eq!(
        (*src_in, *src_out, right.asset_in),
        (
            Seconds::from_integer(3),
            Seconds::from_integer(4),
            Seconds::from_integer(4)
        ),
        "the b side takes the payload's pre-roll: {segs:?}"
    );
}

/// A range that starts or ends with a transition carries only one side of it:
/// refuse rather than paste an orphan blend.
#[test]
fn range_boundary_transitions_are_refused() {
    let mut p = clip_pair();
    let mut h = History::default();
    let batch = add_transition_on(
        &p,
        0,
        3.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let blend = p.timeline.video_track().unwrap().segments[1].clone();
    let asset = p.media[0].id;
    let clip = Segment::Clip(Clip {
        id: 0,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(1),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    });
    assert!(matches!(
        insert_segments_on(&p, 0, 0.0, &[blend.clone(), clip.clone()]),
        Err(EditError::RangeTransition)
    ));
    assert!(matches!(
        insert_segments_on(&p, 0, 0.0, &[clip, blend]),
        Err(EditError::RangeTransition)
    ));
}

/// A transition copied on its own has no adjacent clips to attach to.
#[test]
fn a_standalone_transition_ripple_paste_is_refused() {
    let mut p = clip_pair();
    let mut h = History::default();
    let batch = add_transition_on(
        &p,
        0,
        3.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let blend = p.timeline.video_track().unwrap().segments[1].clone();
    assert!(matches!(
        paste_ripple(&p, &blend, 0.0),
        Err(EditError::PasteOrphanTransition)
    ));
}

#[test]
fn insert_refuses_inside_a_transition() {
    let mut p = clip_pair();
    let batch = add_transition_on(
        &p,
        0,
        3.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    let mut h = History::default();
    h.apply(&mut p, batch, 0).unwrap();

    let payload = Segment::Gap(Gap {
        duration: Seconds::from_integer(1),
    });
    assert!(matches!(
        insert_segments_on(&p, 0, 2.5, &[payload]),
        Err(EditError::PasteTransition)
    ));
}

#[test]
fn inserting_a_gap_at_a_clip_head_needs_no_id() {
    let last = u32::MAX - 1;
    let mut p = fixture();
    set_first_clip_id(&mut p, last);
    let batch = insert_gap_on(&p, 0, 0.0, 15).expect("insert-before keeps the original clip id");
    let mut q = p.clone();
    let mut h = History::default();
    h.apply(&mut q, batch, 0).unwrap();
    assert_eq!(clip_ids(&q), vec![last, 2]);
}

#[test]
fn a_gap_only_range_insert_needs_no_clip_id() {
    let last = u32::MAX - 1;
    let mut p = fixture();
    set_first_clip_id(&mut p, last);
    let gap = Segment::Gap(Gap {
        duration: Seconds::from_integer(1),
    });
    let batch = insert_segments_on(&p, 0, 3.0, &[gap]).expect("a gap payload takes no id");
    let mut q = p.clone();
    let mut h = History::default();
    h.apply(&mut q, batch, 0).unwrap();
    assert_eq!(clip_ids(&q), vec![last, 2]);
}

/// A gap inserted at a blend's far edge moves the blend with the incoming
/// clip: the gap goes before the blend, never between it and the picture it
/// blends into.
#[test]
fn insert_gap_at_a_blend_far_edge_moves_the_blend_with_the_incoming_clip() {
    let mut p = clip_pair(); // [1 src 0..3][2 src 0..3]
    let mut h = History::default();
    let batch = add_transition_on(
        &p,
        0,
        3.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();

    let batch = insert_gap(&p, 3.0, 30).expect("the far edge is an insert point");
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    match &segs[..] {
        [
            Segment::Clip(a),
            Segment::Gap(g),
            Segment::Transition(t),
            Segment::Clip(b),
        ] => {
            assert_eq!(a.id, 1);
            assert_eq!(g.duration, Seconds::from_integer(1));
            assert_eq!(
                p.timeline.video_track().unwrap().start_of(2),
                Seconds::from_integer(3)
            );
            assert_eq!(
                p.timeline.video_track().unwrap().start_of(3),
                Seconds::from_integer(4)
            );
            assert_eq!(t.dur, Seconds::from_integer(1));
            assert_eq!(b.id, 2);
        }
        other => panic!("expected clip/gap/blend/clip, got {other:?}"),
    }
    assert_eq!(
        p.timeline.end(),
        Seconds::from_integer(6),
        "grew by one second"
    );
}

#[test]
fn insert_gap_splits_clip_adds_to_gap_and_grows() {
    // [Clip #1 [0..2) src 1..3] [Gap 1 @2..3] [Clip #2 [3..5)]
    let mut p = fixture();
    let mut h = History::default();
    // Over clip #1 at 1.0: split, insert 1 frame (30fps) between.
    let batch = insert_gap(&p, 1.0, 1).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = p.timeline.video_track().unwrap().segments.clone();
    assert_eq!(segs.len(), 5, "clip split + gap inserted");
    assert!(
        matches!(&segs[0], Segment::Clip(c) if c.id == 1 && c.duration() == Seconds::from_integer(1))
    );
    assert!(matches!(&segs[1], Segment::Gap(g) if g.duration == Seconds::new(1, 30)));
    assert_eq!(
        p.timeline.end(),
        Seconds::from_integer(5) + Seconds::new(1, 30)
    );
    h.undo(&mut p).unwrap();

    // Over the gap at 2.5: the gap grows by the count.
    let batch = insert_gap(&p, 2.5, 15).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert!(
        matches!(&p.timeline.video_track().unwrap().segments[1], Segment::Gap(g) if g.duration == Seconds::new(3, 2))
    );
    assert_eq!(
        p.timeline.end(),
        Seconds::from_integer(5) + Seconds::new(1, 2)
    );
    h.undo(&mut p).unwrap();

    // Past the end at 7.0: void gap + one frame.
    let batch = insert_gap(&p, 7.0, 1).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(
        p.timeline.end(),
        Seconds::from_integer(7) + Seconds::new(1, 30)
    );
    h.undo(&mut p).unwrap();

    // Zero/negative count refuses.
    assert!(matches!(insert_gap(&p, 1.0, 0), Err(EditError::TooShort)));
}

// `_` at a gap's far edge (or a clip head just after a gap) grows that
// gap instead of spawning a second, adjacent one.

#[test]
fn a_negative_position_on_an_empty_track_refuses_gap_and_paste() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    assert!(matches!(
        insert_gap_on(&p, 0, -1.0, 30),
        Err(EditError::NoSegment)
    ));
    let payload = Segment::Gap(Gap {
        duration: Seconds::from_integer(1),
    });
    assert!(matches!(
        paste_on(&p, 0, &payload, -1.0),
        Err(EditError::NoSegment)
    ));
    assert!(matches!(
        insert_segments_on(&p, 0, -1.0, &[payload]),
        Err(EditError::NoSegment)
    ));
    assert!(p.timeline.video_track().unwrap().segments.is_empty());
}

#[test]
fn insert_gap_merges_into_an_adjacent_gap() {
    // [Clip #1 [0..2)] [Gap 1 @2..3] [Clip #2 [3..5)]: `_` at C2's head.
    let mut p = fixture();
    let mut h = History::default();
    let batch = insert_gap(&p, 3.0, 5).unwrap();
    assert!(batch.desc.contains("insert gap"), "{}", batch.desc);
    h.apply(&mut p, batch, 0).unwrap();
    let segs = p.timeline.video_track().unwrap().segments.clone();
    assert_eq!(segs.len(), 3, "no extra gap segment");
    assert!(
        matches!(&segs[1], Segment::Gap(g) if g.duration == Seconds::from_integer(1) + Seconds::new(5, 30))
    );
    assert_eq!(
        p.timeline.end(),
        Seconds::from_integer(5) + Seconds::new(5, 30),
        "followers shifted"
    );
    h.undo(&mut p).unwrap();
    assert_eq!(p.timeline.video_track().unwrap().segments.len(), 3);

    // Trailing gap: `_` at the track end grows it, no new segment.
    let mut q = fixture();
    q.timeline
        .video_track_mut()
        .unwrap()
        .segments
        .push(Segment::Gap(Gap {
            duration: Seconds::from_integer(3),
        })); // trailing [5..8)
    let mut h = History::default();
    let batch = insert_gap(&q, 8.0, 1).unwrap();
    h.apply(&mut q, batch, 0).unwrap();
    let segs = q.timeline.video_track().unwrap().segments.clone();
    assert_eq!(segs.len(), 4, "no extra gap segment");
    assert!(
        matches!(&segs[3], Segment::Gap(g) if g.duration == Seconds::from_integer(3) + Seconds::new(1, 30))
    );
}

/// Pasting a range with a full-fade transition gives its owner id a fresh
/// sequence id instead of reusing the source owner and colliding.
#[test]
fn pasting_a_range_with_a_full_fade_allocates_a_fresh_owner_id() {
    let mut p = clip_pair();
    let asset = p.media[0].id;
    p.timeline.video_track_mut().unwrap().segments = vec![crate::testing::clip(1, asset, 0, 2)];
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
    let Segment::Transition(fade) = p.timeline.video_track().unwrap().segments[0].clone() else {
        panic!("expected the transition-only span")
    };
    let payload = vec![
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        Segment::Transition(fade),
        crate::testing::clip(9, asset, 0, 2),
    ];
    let batch = insert_segments_on(&p, 0, 2.0, &payload).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    let transitions: Vec<_> = segs
        .iter()
        .filter_map(|s| match s {
            Segment::Transition(t) => Some(t),
            _ => None,
        })
        .collect();
    assert_eq!(transitions.len(), 2, "{segs:?}");
    assert_ne!(transitions[0].id, transitions[1].id);
    let old_owner = transitions[0].b.owner().expect("source fade owner");
    let new_owner = transitions[1].b.owner().expect("pasted fade owner");
    assert!(old_owner != new_owner, "the pasted owner id is fresh");
    assert!(matches!(
        &transitions[1].b,
        TransitionSource::Clip { owner: Some(_), .. }
    ));
    p.validate().expect("the pasted range keeps ids unique");
}

#[test]
fn insert_gap_at_a_fade_far_edge_with_gap_after_keeps_gap_after_the_fade() {
    use crate::timeline::{Transition, TransitionKind, TransitionSource};
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        crate::testing::clip(1, a, 0, 2),
        Segment::Transition(Transition {
            id: 2,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::FadeBlack,
            a: TransitionSource::Clip {
                asset: a,
                src_in: Seconds::from_integer(2),
                src_out: Seconds::from_integer(3),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Black,
        }),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(2),
        }),
    ];
    let batch = insert_gap(&p, 3.0, 30).expect("gap after a black side grows after the fade");
    let mut h = History::default();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert!(matches!(segs[0], Segment::Clip(_)));
    assert!(matches!(segs[1], Segment::Transition(_)));
    assert!(
        matches!(&segs[2], Segment::Gap(g) if g.duration == Seconds::from_integer(3)),
        "the gap stays after the black side and grows: {segs:?}"
    );
    assert_eq!(p.timeline.end(), Seconds::from_integer(6));
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
}

#[test]
fn remove_span_on_refuses_transition_only_span_without_owner() {
    use crate::timeline::{TransitionKind, TransitionSource};
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Transition(crate::timeline::Transition {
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
    let before = p.timeline.video_track().unwrap().segments.clone();
    let mut next = Some(20);
    let err = remove_span_on(
        &p,
        0,
        Seconds::from_integer(1),
        Seconds::from_integer(4),
        &mut next,
    )
    .unwrap_err();
    assert!(matches!(err, EditError::Transition), "{err:?}");
    assert_eq!(p.timeline.video_track().unwrap().segments, before);
}

#[test]
fn insert_gap_at_a_gap_after_a_clip_blend_keeps_the_blend_valid() {
    use crate::timeline::{Transition, TransitionKind, TransitionSource};
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip::new(
            1,
            a,
            Seconds::from_integer(0),
            Seconds::from_integer(3),
        )),
        Segment::Transition(Transition {
            id: 2,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Clip {
                asset: a,
                src_in: Seconds::from_integer(3),
                src_out: Seconds::from_integer(4),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Clip {
                asset: a,
                src_in: Seconds::from_integer(2),
                src_out: Seconds::from_integer(3),
                effects: Vec::new(),
                owner: None,
            },
        }),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        Segment::Clip(Clip::new(
            3,
            a,
            Seconds::from_integer(3),
            Seconds::from_integer(5),
        )),
    ];
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let batch = insert_gap(&p, 4.0, 30).expect("insert gap at the gap after a blend");
    let mut h = History::default();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert!(
        matches!(&segs[..], [Segment::Clip(_), Segment::Transition(_), Segment::Gap(g), Segment::Clip(_)]
            if g.duration == Seconds::from_integer(2)),
        "the gap grows after the blend, not before it: {segs:?}"
    );
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
}
