//! Deletes: clip, gap, range, transition-aware, and sync span removal.

use super::*;

#[test]
fn range_delete_folds_the_new_neighbours() {
    let mut p = fixture();
    let a = p.media[0].id;
    let clip = |id, in_, out| {
        Segment::Clip(Clip {
            id,
            asset: a,
            asset_in: Seconds::from_integer(in_),
            asset_out: Seconds::from_integer(out),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
        })
    };

    // [gap 1][clip #1][gap 1][clip #2]: deleting only clip #1 joins the two
    // gaps; the model must never hold two adjacent Gap segments.
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        clip(1, 0, 2),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        clip(2, 2, 4),
    ];
    let batch = delete_range_on(&p, 0, 1, 1, true).unwrap();
    assert!(batch.desc.contains("merged"), "{}", batch.desc);
    let mut h = History::default();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 2, "{segs:?}");
    assert!(matches!(&segs[0], Segment::Gap(g) if g.duration == Seconds::from_integer(2)));
    assert!(matches!(&segs[1], Segment::Clip(c) if c.id == 2));
    h.undo(&mut p).unwrap();
    assert_eq!(p.timeline.video_track().unwrap().segments.len(), 4);

    // Two contiguous halves around the deleted middle clip merge back.
    let mut p = fixture();
    p.timeline.video_track_mut().unwrap().segments =
        vec![clip(1, 0, 2), clip(2, 2, 3), clip(3, 2, 5)];
    let mut h = History::default();
    let batch = delete_range_on(&p, 0, 1, 1, true).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 1, "{segs:?}");
    assert!(
        matches!(&segs[0], Segment::Clip(c) if c.id == 1 && c.asset_out == Seconds::from_integer(5))
    );
}

#[test]
fn dd_replaces_clip_with_gap_d_removes() {
    let mut p = fixture();
    let mut h = History::default();
    // dd the first clip: a gap replaces it, fusing with the
    // neighboring gap into one — end preserved
    let batch = delete_under(&p, 1.0).unwrap();
    assert!(batch.desc.contains("merged gaps"), "{}", batch.desc);
    h.apply(&mut p, batch, 0).unwrap();
    let track = p.timeline.video_track().unwrap();
    assert_eq!(track.segments.len(), 2);
    assert!(
        matches!(&track.segments[0], Segment::Gap(g) if g.duration == Seconds::from_integer(3))
    );
    assert_eq!(p.timeline.end(), Seconds::from_integer(5), "end preserved");
    h.undo(&mut p).unwrap();
    assert_eq!(clip_ids(&p), vec![1, 2]);
    assert_eq!(p.timeline.video_track().unwrap().segments.len(), 3);

    // D the clip: removed, timeline shrinks by 2
    let batch = delete_ripple(&p, 1.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(clip_ids(&p), vec![2]);
    // the trailing gap survives (tail size preserved): end = 1(gap) + 2(clip)
    assert_eq!(
        p.timeline.end(),
        Seconds::from_integer(3),
        "shrunk by the clip only"
    );

    // D the gap (re-inserted by undo? no — fresh fixture): D on a gap
    // shrinks the timeline by the gap's length
    let mut p2 = fixture();
    let batch = delete_ripple(&p2, 2.5).unwrap(); // the 1s gap
    h.apply(&mut p2, batch, 0).unwrap();
    assert_eq!(
        clip_by_id(&p2, 2).duration(),
        Seconds::from_integer(2),
        "spans intact"
    );
    assert_eq!(p2.timeline.end(), Seconds::from_integer(4), "shrunk by 1");
}

#[test]
fn dd_on_trailing_gap_removes_it() {
    let mut p = fixture();
    p.timeline
        .video_track_mut()
        .unwrap()
        .segments
        .push(Segment::Gap(Gap {
            duration: Seconds::from_integer(3),
        })); // trailing [5..8)
    let mut h = History::default();
    let batch = delete_under(&p, 6.5).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(p.timeline.end(), Seconds::from_integer(5), "tail gone");
    h.undo(&mut p).unwrap();
    assert_eq!(p.timeline.end(), Seconds::from_integer(8));
}

#[test]
fn d_on_gap_between_matching_clips_rejoins_them() {
    // [Clip #1 [0..2) src 1..3] [Gap 1] [Clip #5 [3..5) src 3..5]:
    // contiguous halves of one source range.
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip {
            id: 1,
            asset: a,
            asset_in: Seconds::from_integer(1),
            asset_out: Seconds::from_integer(3),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
        }),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        Segment::Clip(Clip {
            id: 5,
            asset: a,
            asset_in: Seconds::from_integer(3),
            asset_out: Seconds::from_integer(5),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
        }),
    ];
    let mut h = History::default();
    let batch = delete_ripple(&p, 2.5).unwrap();
    assert!(batch.desc.contains("merged clips #1+#5"), "{}", batch.desc);
    h.apply(&mut p, batch, 0).unwrap();
    // one clip, earlier id, whole source range
    assert_eq!(clip_ids(&p), vec![1]);
    let c = clip_by_id(&p, 1);
    assert_eq!(c.asset_in, Seconds::from_integer(1));
    assert_eq!(c.asset_out, Seconds::from_integer(5));
    assert_eq!(p.timeline.end(), Seconds::from_integer(4));
    h.undo(&mut p).unwrap();
    assert_eq!(clip_ids(&p), vec![1, 5]);
    assert_eq!(p.timeline.end(), Seconds::from_integer(5));
}

#[test]
fn d_on_gap_between_unrelated_clips_leaves_both() {
    let mut p = fixture(); // clip #1 src 1..3, clip #2 src 0..2: not contiguous
    let mut h = History::default();
    let batch = delete_ripple(&p, 2.5).unwrap();
    assert!(!batch.desc.contains("merged"), "{}", batch.desc);
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(clip_ids(&p), vec![1, 2]);
    assert_eq!(p.timeline.end(), Seconds::from_integer(4));
    h.undo(&mut p).unwrap();
    assert_eq!(clip_ids(&p), vec![1, 2]);
}

#[test]
fn dd_clip_between_gaps_merges_into_one() {
    // [Gap 2] [Clip #1 dur 2] [Gap 3]: dd the clip.
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Gap(Gap {
            duration: Seconds::from_integer(2),
        }),
        Segment::Clip(Clip {
            id: 1,
            asset: a,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(2),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
        }),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(3),
        }),
    ];
    let mut h = History::default();
    let batch = delete_under(&p, 3.0).unwrap();
    assert!(batch.desc.contains("merged gaps"), "{}", batch.desc);
    h.apply(&mut p, batch, 0).unwrap();
    let track = p.timeline.video_track().unwrap();
    assert_eq!(track.segments.len(), 1);
    assert!(
        matches!(&track.segments[0], Segment::Gap(g) if g.duration == Seconds::from_integer(7))
    );
    assert_eq!(p.timeline.end(), Seconds::from_integer(7), "end preserved");
    h.undo(&mut p).unwrap();
    assert_eq!(p.timeline.video_track().unwrap().segments.len(), 3);
    assert_eq!(clip_ids(&p), vec![1]);
}

#[test]
fn d_on_clip_between_gaps_merges_the_gaps() {
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        Segment::Clip(Clip {
            id: 1,
            asset: a,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(2),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
        }),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
    ];
    let mut h = History::default();
    let batch = delete_ripple(&p, 2.0).unwrap();
    assert!(batch.desc.contains("merged gaps"), "{}", batch.desc);
    h.apply(&mut p, batch, 0).unwrap();
    let track = p.timeline.video_track().unwrap();
    assert_eq!(track.segments.len(), 1);
    assert!(
        matches!(&track.segments[0], Segment::Gap(g) if g.duration == Seconds::from_integer(2))
    );
    assert_eq!(
        p.timeline.end(),
        Seconds::from_integer(2),
        "shrunk by the clip"
    );
    h.undo(&mut p).unwrap();
    assert_eq!(clip_ids(&p), vec![1]);
}

#[test]
fn range_delete_restores_boundary_transition_handles() {
    let mut p = clip_pair(); // [C1 0..3][C2 0..3]
    let mut h = History::default();
    let batch = add_transition(
        &p,
        0,
        3.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let before = p.timeline.video_track().unwrap().segments.clone();
    assert_eq!(before.len(), 3, "{before:?}");

    // Deleting [C1, transition] restores C2's trimmed head.
    let batch = delete_range_on(&p, 0, 0, 1, true).unwrap();
    assert!(batch.desc.contains("through transitions"), "{}", batch.desc);
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 1, "{segs:?}");
    assert!(matches!(
        &segs[0],
        Segment::Clip(c) if c.asset_in == Seconds::from_integer(0)
            && c.asset_out == Seconds::from_integer(3)
    ));
    h.undo(&mut p).unwrap();
    assert_eq!(
        p.timeline.video_track().unwrap().segments,
        before,
        "one undo restores the whole track"
    );
}

#[test]
fn range_delete_of_only_a_transition_keeps_dd_semantics() {
    let mut p = clip_pair();
    let mut h = History::default();
    let batch = add_transition(
        &p,
        0,
        3.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();

    let batch = delete_range_on(&p, 0, 1, 1, true).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 2, "{segs:?}");
    assert!(matches!(
        &segs[0],
        Segment::Clip(c) if c.asset_out == Seconds::from_integer(3)
    ));
    assert!(matches!(
        &segs[1],
        Segment::Clip(c) if c.asset_in == Seconds::from_integer(0)
    ));
}

#[test]
fn range_delete_through_transition_and_neighbour_keeps_the_other_handle() {
    let mut p = clip_pair();
    let mut h = History::default();
    let batch = add_transition(
        &p,
        0,
        3.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();

    // [transition, C2] leaves C1 with its tail restored.
    let batch = delete_range_on(&p, 0, 1, 2, true).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 1, "{segs:?}");
    assert!(matches!(
        &segs[0],
        Segment::Clip(c) if c.asset_out == Seconds::from_integer(3)
    ));
}

fn transitioned_pair() -> Project {
    let mut p = clip_pair();
    let batch = add_transition(
        &p,
        0,
        3.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    History::default().apply(&mut p, batch, 0).unwrap();
    p
}

/// `[C1 0..3][T1][C2 0..3][T2][C3 0..3]` with 1 s blends, so C2 is trimmed
/// on both sides: `[C1 0..2][T1 1s][C2 1..2][T2 1s][C3 1..3]`, 7 s long.
fn transitioned_trio() -> Project {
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
        })
    };
    p.timeline.video_track_mut().unwrap().segments =
        vec![clip(1, 0, 3), clip(2, 0, 3), clip(3, 0, 3)];
    let mut h = History::default();
    let first = add_transition(
        &p,
        0,
        3.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, first, 0).unwrap();
    let second = add_transition(
        &p,
        0,
        5.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, second, 0).unwrap();
    p
}

#[test]
fn deleting_a_clip_between_two_transitions_restores_both_handles() {
    // dd: both neighbours get their trimmed source edges back and the target's
    // visible span becomes a gap, so the timeline length is preserved.
    let mut p = transitioned_trio();
    // C2 now holds the source head T2 borrowed, so its visible span is 1 s.
    assert_eq!(clip_by_id(&p, 2).duration(), Seconds::from_integer(1));
    assert_eq!(p.timeline.end(), Seconds::from_integer(7));
    let mut h = History::default();
    let batch = delete_clip_by_id_on(&p, 0, 2).unwrap();
    assert!(
        batch.desc.contains("removed 2 adjacent transitions"),
        "{}",
        batch.desc
    );
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 3, "{segs:?}");
    assert!(matches!(
        &segs[0],
        Segment::Clip(c) if c.id == 1
            && c.asset_in == Seconds::from_integer(0)
            && c.asset_out == Seconds::from_integer(3)
    ));
    assert!(matches!(&segs[1], Segment::Gap(g) if g.duration == Seconds::from_integer(1)));
    assert!(matches!(
        &segs[2],
        Segment::Clip(c) if c.id == 3
            && c.asset_in == Seconds::from_integer(0)
            && c.asset_out == Seconds::from_integer(3)
    ));
    assert_eq!(
        p.timeline.end(),
        Seconds::from_integer(7),
        "dd leaves the target's span as a gap"
    );
    h.undo(&mut p).unwrap();
    assert_eq!(
        p.timeline.video_track().unwrap().segments.len(),
        5,
        "one undo restores both blends and C2"
    );

    // D: both handles restored, C2's visible span rippled out.
    let mut p = transitioned_trio();
    let mut h = History::default();
    let batch = delete_ripple_on(&p, 0, 3.5).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 2, "{segs:?}");
    assert!(matches!(
        &segs[0],
        Segment::Clip(c) if c.id == 1
            && c.asset_in == Seconds::from_integer(0)
            && c.asset_out == Seconds::from_integer(3)
    ));
    assert!(matches!(
        &segs[1],
        Segment::Clip(c) if c.id == 3
            && c.asset_in == Seconds::from_integer(0)
            && c.asset_out == Seconds::from_integer(3)
    ));
    assert_eq!(
        p.timeline.end(),
        Seconds::from_integer(6),
        "D shrinks the timeline by C2's visible span"
    );
    h.undo(&mut p).unwrap();
    assert_eq!(p.timeline.end(), Seconds::from_integer(7));
}

#[test]
fn deleting_a_clip_beside_a_transition_removes_the_blend_and_restores_the_other_side() {
    let mut p = transitioned_pair(); // [C1 0..2][T][C2 3..5]
    let mut h = History::default();
    let batch = delete_clip_by_id_on(&p, 0, 1).unwrap();
    assert!(batch.desc.contains("adjacent transition"), "{}", batch.desc);
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 2, "{segs:?}");
    assert!(matches!(&segs[0], Segment::Gap(g) if g.duration == Seconds::from_integer(2)));
    assert!(matches!(
        &segs[1],
        Segment::Clip(c) if c.asset_in == Seconds::from_integer(0)
            && c.asset_out == Seconds::from_integer(3)
    ));
    h.undo(&mut p).unwrap();
    assert_eq!(p.timeline.video_track().unwrap().segments.len(), 3);
}

#[test]
fn ripple_deleting_a_clip_beside_a_transition_restores_the_other_side() {
    let mut p = transitioned_pair();
    let mut h = History::default();
    let batch = delete_ripple_on(&p, 0, 0.5).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 1, "{segs:?}");
    assert!(matches!(
        &segs[0],
        Segment::Clip(c) if c.asset_in == Seconds::from_integer(0)
            && c.asset_out == Seconds::from_integer(3)
    ));
}

#[test]
fn deleting_a_gap_beside_a_transition_restores_the_clip_side() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip {
            id: 1,
            asset: a,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(3),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
        }),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
    ];
    let mut h = History::default();
    let batch = add_transition(
        &p,
        0,
        3.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();

    // The transition is between the clip and the gap; deleting the gap
    // removes it and gives the clip its tail back.
    let batch = delete_ripple_on(&p, 0, 3.5).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 1, "{segs:?}");
    assert!(matches!(
        &segs[0],
        Segment::Clip(c) if c.asset_in == Seconds::from_integer(0)
            && c.asset_out == Seconds::from_integer(3)
    ));
}

#[test]
fn deleting_the_right_clip_beside_a_transition_restores_the_left_tail() {
    let mut p = transitioned_pair(); // [C1 0..2][T][C2 3..5]
    let mut h = History::default();
    let batch = delete_clip_by_id_on(&p, 0, 2).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 2, "{segs:?}");
    assert!(matches!(
        &segs[0],
        Segment::Clip(c) if c.asset_in == Seconds::from_integer(0)
            && c.asset_out == Seconds::from_integer(3)
    ));
    assert!(matches!(&segs[1], Segment::Gap(g) if g.duration == Seconds::from_integer(2)));
}

#[test]
fn deleting_the_right_clip_beside_a_transition_with_ripple_restores_the_left_tail() {
    let mut p = transitioned_pair(); // [C1 0..2][T][C2 3..5]
    let mut h = History::default();
    let batch = delete_ripple_on(&p, 0, 4.0).unwrap();
    assert!(batch.desc.contains("through transitions"), "{}", batch.desc);
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 1, "{segs:?}");
    assert!(matches!(
        &segs[0],
        Segment::Clip(c) if c.asset_in == Seconds::from_integer(0)
            && c.asset_out == Seconds::from_integer(3)
    ));
    assert_eq!(p.timeline.end(), Seconds::from_integer(3));
}

#[test]
fn deleting_both_sides_of_a_transition_removes_the_blend() {
    let mut p = transitioned_pair(); // [C1 0..2][T][C2 3..5]
    let before = p.timeline.video_track().unwrap().segments.clone();
    let mut h = History::default();
    // The range covers both sides and the blend between them, so it must take
    // the transition-aware path, not a generic removal that happens to leave
    // the track empty.
    let batch = delete_range_on(&p, 0, 0, 2, true).unwrap();
    assert!(batch.desc.contains("through transitions"), "{}", batch.desc);
    h.apply(&mut p, batch, 0).unwrap();
    assert!(
        p.timeline.video_track().unwrap().segments.is_empty(),
        "both clips and the blend are gone"
    );
    assert_eq!(p.timeline.end(), Seconds::from_integer(0));
    h.undo(&mut p).unwrap();
    assert_eq!(
        p.timeline.video_track().unwrap().segments,
        before,
        "one undo restores the whole track"
    );
}

// `blend_index_at` falls back to the last segment only when that segment *is*
// a blend; a clip (or gap) ending at the timeline end must not masquerade as
// one just because `index_at` is half-open.

#[test]
fn a_lookup_at_the_end_of_a_clip_ending_timeline_finds_no_transition() {
    let p = transitioned_pair(); // [C1 0..2][T 2..3][C2 3..5]
    assert_eq!(
        p.timeline.video_track().unwrap().end(),
        Seconds::from_integer(5)
    );
    assert!(
        transition_at(&p, 0, 5.0).unwrap().is_none(),
        "the last segment is a clip, so the timeline end is not inside a blend"
    );
}

// The sync-ripple half: cut a time span out of another track, keep the
// outside material, and give the split-off right piece a fresh id.

#[test]
fn remove_span_cuts_a_clip_and_allocates_a_fresh_id() {
    let p = fixture();
    let mut next = Some(50);
    let batch = remove_span_on(&p, 0, Seconds::new(1, 2), Seconds::new(7, 2), &mut next).unwrap();
    let mut q = p.clone();
    let mut h = History::default();
    h.apply(&mut q, batch, 0).unwrap();
    let segs = &q.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 2, "{segs:?}");
    assert_eq!(
        q.timeline.video_track().unwrap().end(),
        Seconds::from_integer(2)
    );
    assert!(
        matches!(&segs[0], Segment::Clip(c) if c.id == 1 && c.duration() == Seconds::new(1, 2))
    );
    assert!(matches!(&segs[1], Segment::Clip(c) if c.id == 51 && c.asset_in == Seconds::new(1, 2)));
}

#[test]
fn remove_span_merges_the_gap_ends() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 1,
        asset: a,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(10),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    })];
    // A gap inside the clip is not possible; use a track that is one long gap.
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Gap(Gap {
        duration: Seconds::from_integer(4),
    })];
    let mut next = Some(50);
    let batch = remove_span_on(
        &p,
        0,
        Seconds::from_integer(1),
        Seconds::from_integer(3),
        &mut next,
    )
    .unwrap();
    let mut q = p.clone();
    let mut h = History::default();
    h.apply(&mut q, batch, 0).unwrap();
    let segs = &q.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 1, "the two gap ends merge: {segs:?}");
    assert!(matches!(&segs[0], Segment::Gap(g) if g.duration == Seconds::from_integer(2)));
}

#[test]
fn remove_span_refuses_a_transition_edge() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    let clip = |id, ain: i64, aout: i64| {
        Segment::Clip(Clip {
            id,
            asset: a,
            asset_in: Seconds::from_integer(ain),
            asset_out: Seconds::from_integer(aout),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
        })
    };
    p.timeline.video_track_mut().unwrap().segments = vec![clip(1, 0, 2), clip(2, 2, 4)];
    let batch = add_transition(
        &p,
        0,
        2.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    let mut h = History::default();
    h.apply(&mut p, batch, 0).unwrap();
    let tr = p.timeline.video_track().unwrap();
    let ti = tr
        .segments
        .iter()
        .position(|s| matches!(s, Segment::Transition(_)))
        .unwrap();
    let start = tr.start_of(ti);
    let end = start + tr.segments[ti].duration();
    let mut next = Some(50);
    assert!(matches!(
        remove_span_on(&p, 0, start + Seconds::new(1, 30), end, &mut next),
        Err(EditError::Transition)
    ));
}

/// Deleting the clip side of a fade leaves the transition's span in the
/// adjacent gap: the black side has no clip handle to restore. This is the
/// row the delete-a-side matrix was missing (the clip↔clip rows are covered
/// above; a black-side survivor was not).
#[test]
fn deleting_the_clip_side_of_a_fade_joins_the_gap() {
    let mut p = fixture(); // [C1 0..2][gap 2..3][C2 3..5]
    let mut h = History::default();
    let batch = add_transition(
        &p,
        0,
        2.0,
        TransitionKind::FadeBlack,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let before = p.timeline.end();
    assert_eq!(p.timeline.video_track().unwrap().segments.len(), 4);

    let batch = delete_clip_by_id_on(&p, 0, 1).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(p.timeline.end(), before, "the fade span stays in the gap");
    assert!(
        matches!(&segs[0], Segment::Gap(g) if *g == Gap { duration: Seconds::from_integer(3) }),
        "C1's span, the fade and the gap fuse into one gap: {segs:?}"
    );
    assert_eq!(clip_ids(&p), vec![2]);
}

/// A head fade has no clip on its black side, so deleting its only clip must
/// leave the blend's span in the new gap: the track keeps its length.
#[test]
fn deleting_a_clip_under_a_head_fade_joins_the_fade_to_the_gap() {
    let mut p = fixture();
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
    let before = p.timeline.end();
    assert_eq!(before, Seconds::from_integer(4));

    let batch = delete_clip_by_id_on(&p, 0, 1).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(
        p.timeline.end(),
        before,
        "the fade span joins the gap at the timeline edge"
    );
    assert!(
        matches!(&p.timeline.video_track().unwrap().segments[..],
            [Segment::Gap(g)] if g.duration == Seconds::from_integer(4)),
        "{:?}",
        p.timeline.video_track().unwrap().segments
    );
}

/// The tail mirror: a trailing fade's span must join the gap rather than
/// shortening the track.
#[test]
fn deleting_a_clip_under_a_tail_fade_joins_the_fade_to_the_gap() {
    let mut p = fixture();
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
    let before = p.timeline.end();
    assert_eq!(before, Seconds::from_integer(4));

    let batch = delete_clip_by_id_on(&p, 0, 1).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(
        p.timeline.end(),
        before,
        "the trailing fade span joins the gap"
    );
    assert!(
        matches!(&p.timeline.video_track().unwrap().segments[..],
            [Segment::Gap(g)] if g.duration == Seconds::from_integer(4)),
        "{:?}",
        p.timeline.video_track().unwrap().segments
    );
}

// A plain `dd` on a gap beside a blend follows the same rule as a ripple
// delete: the gap goes, the blend goes, and the surviving clip's handle is
// restored — the timeline shrinks by the gap.
#[test]
fn dd_on_a_gap_beside_a_blend_follows_the_ripple_rule() {
    let mut p = fixture();
    let asset = p.media[0].id;
    let clip = |id, in_, out| {
        Segment::Clip(Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(in_),
            asset_out: Seconds::from_integer(out),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
        })
    };
    p.timeline.video_track_mut().unwrap().segments = vec![
        clip(1, 0, 1),
        Segment::Transition(Transition {
            id: 2,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Clip {
                asset,
                src_in: Seconds::from_integer(1),
                src_out: Seconds::from_integer(2),
                effects: Vec::new(),
            },
            b: TransitionSource::Black,
        }),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        clip(3, 1, 2),
    ];
    let mut h = History::default();

    let batch = delete_under(&p, 2.5).expect("a gap beside a blend deletes");
    assert!(batch.desc.contains("through transitions"), "{}", batch.desc);
    h.apply(&mut p, batch, 0).unwrap();

    let track = p.timeline.video_track().unwrap();
    assert_eq!(track.segments.len(), 2, "{:?}", track.segments);
    assert!(
        matches!(&track.segments[0], Segment::Clip(c) if c.id == 1
            && c.asset_out == Seconds::from_integer(2)),
        "C1's borrowed tail is restored: {:?}",
        track.segments
    );
    assert!(matches!(&track.segments[1], Segment::Clip(c) if c.id == 3));
    assert_eq!(
        p.timeline.end(),
        Seconds::from_integer(3),
        "the gap and the blend span are gone"
    );
}

/// A lift replaces the range's span with an equal gap: followers stay put and
/// boundary gaps merge. Extract (`ripple`) is the default the old callers and
/// wire requests keep.
#[test]
fn lift_leaves_a_same_length_gap_at_start_middle_and_end() {
    // [clip #1 0..2][gap 1 2..3][clip #2 3..5]
    let mut start = fixture();
    let before = start.timeline.video_track().unwrap().clone();
    let batch = delete_range_on(&start, 0, 0, 0, false).unwrap();
    History::default().apply(&mut start, batch, 0).unwrap();
    let segs = &start.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 2, "{segs:?}");
    assert!(matches!(&segs[0], Segment::Gap(g) if g.duration == Seconds::from_integer(3)));
    assert!(matches!(&segs[1], Segment::Clip(c) if c.id == 2));
    assert_eq!(start.timeline.end(), before.end(), "length preserved");

    // Lifting an isolated gap is already the gap it asks for: no history.
    let mut middle = fixture();
    let batch = delete_range_on(&middle, 0, 1, 1, false).unwrap();
    assert!(batch.ops.is_empty(), "{}", batch.desc);
    assert_eq!(
        middle.timeline.video_track().unwrap().segments,
        fixture().timeline.video_track().unwrap().segments
    );

    // A tail lift folds into the preceding gap.
    let mut end = fixture();
    let index = end.timeline.video_track().unwrap().segments.len() - 1;
    let batch = delete_range_on(&end, 0, index, index, false).unwrap();
    History::default().apply(&mut end, batch, 0).unwrap();
    let segs = &end.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 2, "{segs:?}");
    assert!(matches!(&segs[0], Segment::Clip(c) if c.id == 1));
    assert!(matches!(&segs[1], Segment::Gap(g) if g.duration == Seconds::from_integer(3)));
    assert_eq!(end.timeline.end(), before.end());

    // Extract over the same start range still ripples the followers left.
    let mut extract = fixture();
    let batch = delete_range_on(&extract, 0, 0, 0, true).unwrap();
    History::default().apply(&mut extract, batch, 0).unwrap();
    assert_eq!(
        extract.timeline.end(),
        before.end() - Seconds::from_integer(2)
    );
}

/// Lifting a range that includes a blend drops it with the span: no dangling
/// side, no rewritten outside clip, and the track length is unchanged.
#[test]
fn lift_through_a_transition_leaves_a_clean_gap() {
    let mut p = clip_pair(); // [C1 0..3][C2 0..3]
    let mut h = History::default();
    let batch = add_transition(
        &p,
        0,
        3.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    // [C1' 0..2][T 2..3][C2' 3..5]
    let end = p.timeline.end();

    // Selecting the left clip also selects the blend at its far edge.
    let batch = delete_range_on(&p, 0, 0, 0, false).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 2, "{segs:?}");
    assert!(matches!(&segs[0], Segment::Gap(g) if g.duration == Seconds::from_integer(3)));
    assert!(
        matches!(&segs[1], Segment::Clip(c) if c.id == 2 && c.asset_in == Seconds::from_integer(1)),
        "the outside clip keeps the handle it already had"
    );
    assert_eq!(p.timeline.end(), end, "lift preserves the length");
    assert!(
        !p.timeline
            .video_track()
            .unwrap()
            .segments
            .iter()
            .any(|s| matches!(s, Segment::Transition(_)))
    );
    h.undo(&mut p).unwrap();
    assert!(matches!(
        p.timeline.video_track().unwrap().segments[1],
        Segment::Transition(_)
    ));
}
