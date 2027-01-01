//! Replace paste (`p`) and ripple paste (`P`), including the gap payloads.

use super::super::super::util::at_least_a_frame;
use super::*;

#[test]
fn p_replaces_underneath() {
    // fixture: [Clip #1 [0..2) src 1..3] [Gap 1 @2..3] [Clip #2 [3..5) src 0..2]
    let mut p = fixture();
    let mut h = History::default();
    let snapshot = clip_by_id(&p, 1); // 2s

    // Over the tail of the gap and 1.5s into clip #2: the gap is
    // replaced up to the paste, #2 is trimmed at its near edge.
    let batch = paste(&p, &Segment::Clip(snapshot.clone()), 2.5).unwrap();
    assert!(batch.desc.contains("trimmed clip #2"), "{}", batch.desc);
    h.apply(&mut p, batch, 0).unwrap();
    let segs = p.timeline.video_track().unwrap().segments.clone();
    assert_eq!(clip_ids(&p), vec![1, 3, 2]);
    assert!(matches!(&segs[1], Segment::Gap(g) if g.duration == Seconds::new(1, 2)));
    assert_eq!(
        clip_by_id(&p, 3).duration(),
        Seconds::from_integer(2),
        "pasted"
    );
    let c2 = clip_by_id(&p, 2);
    assert_eq!(c2.asset_in, Seconds::new(3, 2), "trimmed head");
    assert_eq!(c2.duration(), Seconds::new(1, 2));
    assert_eq!(
        p.timeline.end(),
        Seconds::from_integer(5),
        "length unchanged"
    );
    h.undo(&mut p).unwrap();
    assert_eq!(clip_ids(&p), vec![1, 2]);
    assert_eq!(p.timeline.video_track().unwrap().segments.len(), 3);

    // Fully covering the gap and #2: #2 is removed, the paste grows to
    // fill exactly the space it overwrote.
    let three = Clip {
        id: 0,
        asset: 1,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(3),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    };
    let batch = paste(&p, &Segment::Clip(three.clone()), 2.0).unwrap();
    assert!(batch.desc.contains("replaced clip #2"), "{}", batch.desc);
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(clip_ids(&p), vec![1, 3]);
    assert_eq!(
        p.timeline.end(),
        Seconds::from_integer(5),
        "length unchanged"
    );
    h.undo(&mut p).unwrap();
    assert_eq!(clip_ids(&p), vec![1, 2]);

    // Wholly inside clip #1: the clip splits, the right half gets a
    // fresh id, and the paste sits between the halves.
    let half = Clip {
        id: 0,
        asset: 1,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::new(1, 2),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    };
    let batch = paste(&p, &Segment::Clip(half.clone()), 1.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(clip_ids(&p), vec![1, 3, 4, 2]);
    assert_eq!(
        clip_by_id(&p, 1).duration(),
        Seconds::from_integer(1),
        "head half"
    );
    assert_eq!(
        (clip_by_id(&p, 4).asset_in, clip_by_id(&p, 4).duration()),
        (Seconds::new(5, 2), Seconds::new(1, 2)),
        "tail half keeps the source tail"
    );
    assert_eq!(p.timeline.end(), Seconds::from_integer(5));
    h.undo(&mut p).unwrap();
    assert_eq!(clip_ids(&p), vec![1, 2]);

    // Past the end: the void becomes a gap, then the clip; the
    // timeline grows.
    let batch = paste(&p, &Segment::Clip(snapshot.clone()), 6.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let track = p.timeline.video_track().unwrap();
    assert!(
        matches!(&track.segments[3], Segment::Gap(g) if g.duration == Seconds::from_integer(1))
    );
    assert_eq!(clip_ids(&p), vec![1, 2, 3]);
    assert_eq!(p.timeline.end(), Seconds::from_integer(8));
    h.undo(&mut p).unwrap();
    assert_eq!(p.timeline.end(), Seconds::from_integer(5));
}

#[test]
fn p_ripple_inserts_and_grows() {
    let mut p = fixture();
    let mut h = History::default();
    let snapshot = clip_by_id(&p, 1); // 2s
    let _tiny = Clip {
        id: 0,
        asset: 1,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::new(1, 2), // 0.5s
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    };

    // mid-clip: split + insert between
    let batch = paste_ripple(&p, &Segment::Clip(snapshot.clone()), 1.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(clip_ids(&p), vec![1, 3, 4, 2]);
    assert_eq!(
        clip_by_id(&p, 1).duration(),
        Seconds::from_integer(1),
        "left half"
    );
    assert_eq!(
        clip_by_id(&p, 2).duration(),
        Seconds::from_integer(2),
        "source kept"
    );
    assert_eq!(p.timeline.end(), Seconds::from_integer(7), "grew by 2");
    h.undo(&mut p).unwrap();
    assert_eq!(clip_ids(&p), vec![1, 2]);
    assert_eq!(p.timeline.end(), Seconds::from_integer(5));

    // in a gap: the gap splits, followers slide, timeline grows
    let batch = paste_ripple(&p, &Segment::Clip(snapshot.clone()), 2.5).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(p.timeline.end(), Seconds::from_integer(7), "grew by 2");
    h.undo(&mut p).unwrap();
    assert_eq!(p.timeline.end(), Seconds::from_integer(5));

    // past the end: the void becomes a gap, then the clip
    let batch = paste_ripple(&p, &Segment::Clip(snapshot.clone()), 7.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let track = p.timeline.video_track().unwrap();
    assert!(
        matches!(&track.segments[3], Segment::Gap(g) if g.duration == Seconds::from_integer(2))
    );
    assert_eq!(p.timeline.end(), Seconds::from_integer(9));
    h.undo(&mut p).unwrap();
    assert_eq!(p.timeline.end(), Seconds::from_integer(5));

    // at a cut: the paste lands BEFORE the clip; the clip keeps its id
    let batch = paste_ripple(&p, &Segment::Clip(snapshot.clone()), 3.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(
        clip_by_id(&p, 2).duration(),
        Seconds::from_integer(2),
        "source kept"
    );
    assert_eq!(
        clip_by_id(&p, 3).duration(),
        Seconds::from_integer(2),
        "pasted"
    );
    h.undo(&mut p).unwrap();
}

// A ripple paste at/over a transition is refused, not a panic: a
// transition owns its neighbours' trimmed spans and can't be split.

#[test]
fn ripple_paste_over_a_transition_is_refused() {
    let mut p = fixture(); // [C1 0..2][gap 2..3][C2 3..5]
    let mut h = History::default();
    let batch = add_transition_on(
        &p,
        0,
        2.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    // The blend owns [1, 2).
    let snapshot = Segment::Clip(clip_by_id(&p, 2));
    for at in [1.0, 1.5, 1.9] {
        assert!(
            matches!(paste_ripple(&p, &snapshot, at), Err(EditError::Transition)),
            "ripple paste at {at} should be refused"
        );
    }
    // …and a paste next to the blend still works.
    assert!(paste_ripple(&p, &snapshot, 0.5).is_ok());
}

// Appending at/past the end never leaves two adjacent gaps: the void
// between the track end and the playhead is one segment with the payload.

#[test]
fn appending_past_the_end_coalesces_gaps() {
    let gap = Segment::Gap(Gap {
        duration: Seconds::from_integer(1),
    });
    let no_adjacent_gaps = |p: &Project| {
        let segs = &p.timeline.video_track().unwrap().segments;
        assert!(
            !segs
                .windows(2)
                .any(|w| matches!(w, [Segment::Gap(_), Segment::Gap(_)])),
            "adjacent gaps: {segs:?}"
        );
    };

    // An inserted gap past the end: the void [5,7) and the 1 s gap merge.
    let mut p = fixture(); // [C1 0..2][gap 2..3][C2 3..5]
    let mut h = History::default();
    let batch = insert_gap(&p, 7.0, 30).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    no_adjacent_gaps(&p);
    assert_eq!(p.timeline.end(), Seconds::from_integer(8), "void + gap");

    // …and a pasted gap payload too.
    let mut p = fixture();
    let mut h = History::default();
    let batch = paste(&p, &gap, 7.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    no_adjacent_gaps(&p);
    assert_eq!(p.timeline.end(), Seconds::from_integer(8));

    // A track that already ENDS in a gap is the case the fixture above misses:
    // the void must join that gap, never sit beside it.
    let trailing_gap = || {
        let mut p = fixture(); // [C1 0..2][gap 2..3][C2 3..5]
        p.timeline.video_track_mut().unwrap().segments.truncate(2);
        p
    };

    // Inserted gap: 1 s gap + 4 s void + 1 s gap → one 6 s gap.
    let mut p = trailing_gap();
    let mut h = History::default();
    let batch = insert_gap(&p, 7.0, 30).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    no_adjacent_gaps(&p);
    assert_eq!(p.timeline.end(), Seconds::from_integer(8));
    assert_eq!(
        p.timeline.video_track().unwrap().segments.len(),
        2,
        "the payload merged into the trailing gap"
    );

    // Pasted gap payload: the same merge.
    let mut p = trailing_gap();
    let mut h = History::default();
    let batch = paste(&p, &gap, 7.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    no_adjacent_gaps(&p);
    assert_eq!(p.timeline.end(), Seconds::from_integer(8));

    // Pasted clip: the trailing gap grows to the playhead, then the clip lands.
    for ripple in [false, true] {
        let mut p = trailing_gap();
        let mut h = History::default();
        let snapshot = Segment::Clip(clip_by_id(&p, 1));
        let batch = if ripple {
            paste_ripple(&p, &snapshot, 7.0)
        } else {
            paste(&p, &snapshot, 7.0)
        }
        .unwrap();
        h.apply(&mut p, batch, 0).unwrap();
        no_adjacent_gaps(&p);
        let segs = &p.timeline.video_track().unwrap().segments;
        assert_eq!(segs.len(), 3, "the gap stayed one segment");
        assert_eq!(
            segs[1].duration(),
            Seconds::from_integer(5),
            "1 s + 4 s void"
        );
        assert_eq!(p.timeline.end(), Seconds::from_integer(9), "7 + a 2 s clip");
    }
}

// A ripple paste inside a gap whose start is off the frame grid drops the
// sub-frame remainders instead of stranding them (as `paste_on` does).

#[test]
fn a_ripple_paste_in_an_off_grid_gap_leaves_no_slivers() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    let clip = |id, out: Seconds| {
        Segment::Clip(Clip {
            id,
            asset: a,
            asset_in: Seconds::from_integer(0),
            asset_out: out,
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    // A clip ending half a frame early, then a 1 s gap: the playhead at
    // 2.0 is one half-frame into it.
    p.timeline.video_track_mut().unwrap().segments = vec![
        clip(1, Seconds::new(119, 60)),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        clip(2, Seconds::from_integer(2)),
    ];
    let payload = Segment::Clip(clip_by_id(&p, 2));
    let mut h = History::default();
    let batch = paste_ripple(&p, &payload, 2.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    for s in &p.timeline.video_track().unwrap().segments {
        if let Segment::Gap(g) = s {
            assert!(
                at_least_a_frame(&p, &g.duration).is_ok(),
                "no sub-frame gap: {g:?}"
            );
        }
    }
}

#[test]
fn paste_gap_payloads() {
    // [Clip #1 [0..2) src 1..3] [Gap 1 @2..3] [Clip #2 [3..5)]
    let p = fixture();
    let payload = Segment::Gap(Gap {
        duration: Seconds::from_integer(1),
    });

    // Ripple-paste the gap into clip #1: the clip splits.
    let mut q = p.clone();
    let mut h = History::default();
    let batch = paste_ripple(&q, &payload, 1.0).unwrap();
    assert!(batch.desc.contains("gap inserted"), "{}", batch.desc);
    h.apply(&mut q, batch, 0).unwrap();
    assert!(
        matches!(&q.timeline.video_track().unwrap().segments[1], Segment::Gap(g) if g.duration == Seconds::from_integer(1))
    );
    assert_eq!(
        q.timeline.end(),
        Seconds::from_integer(6),
        "grew by the gap"
    );

    // Ripple-paste into the existing gap: they merge.
    let mut q = p.clone();
    let mut h = History::default();
    let batch = paste_ripple(&q, &payload, 2.5).unwrap();
    h.apply(&mut q, batch, 0).unwrap();
    assert!(
        matches!(&q.timeline.video_track().unwrap().segments[1], Segment::Gap(g) if g.duration == Seconds::from_integer(2))
    );
    assert_eq!(q.timeline.end(), Seconds::from_integer(6));

    // Replace-paste the gap at 1.0 overwrites [1,2) with gap and
    // coalesces with the gap already starting at 2.
    let mut q = p.clone();
    let mut h = History::default();
    let batch = paste(&q, &payload, 1.0).unwrap();
    h.apply(&mut q, batch, 0).unwrap();
    assert!(
        matches!(&q.timeline.video_track().unwrap().segments[1], Segment::Gap(g) if g.duration == Seconds::from_integer(2)),
        "coalesced"
    );
    assert_eq!(q.timeline.end(), Seconds::from_integer(5), "length held");

    // Pasting a gap at the END of an existing gap extends it rather
    // than making a second adjacent gap.
    let two = Segment::Gap(Gap {
        duration: Seconds::from_integer(2),
    });
    let mut q = p.clone();
    let mut h = History::default();
    let batch = paste_ripple(&q, &two, 3.0).unwrap();
    h.apply(&mut q, batch, 0).unwrap();
    let segs = q.timeline.video_track().unwrap().segments.clone();
    assert_eq!(segs.len(), 3, "no extra gap segment");
    assert!(
        matches!(&segs[1], Segment::Gap(g) if g.duration == Seconds::from_integer(3)),
        "gap extended"
    );
    assert_eq!(
        q.timeline.end(),
        Seconds::from_integer(7),
        "followers push right"
    );

    // Replace-paste at the gap's end extends it and overwrites the
    // covered span (length held).
    let mut q = p.clone();
    let mut h = History::default();
    let batch = paste(&q, &two, 3.0).unwrap();
    h.apply(&mut q, batch, 0).unwrap();
    let segs = q.timeline.video_track().unwrap().segments.clone();
    assert_eq!(segs.len(), 2, "clip #2 overwritten, no extra gap");
    assert!(matches!(&segs[1], Segment::Gap(g) if g.duration == Seconds::from_integer(3)));
    assert_eq!(q.timeline.end(), Seconds::from_integer(5), "length held");
}

#[test]
fn a_gap_paste_that_splits_a_clip_takes_the_last_id_then_refuses() {
    let last = u32::MAX - 1;
    let payload = Segment::Gap(Gap {
        duration: Seconds::new(1, 2),
    });
    for ripple in [false, true] {
        // A gap payload spends no id itself; the split tail takes the one
        // fresh id, which is the last legal one.
        let mut p = fixture();
        set_first_clip_id(&mut p, last - 1);
        let batch = if ripple {
            paste_ripple_on(&p, 0, &payload, 0.5)
        } else {
            paste_on(&p, 0, &payload, 0.5)
        }
        .expect("the split tail fits at the last legal id");
        let mut q = p.clone();
        let mut h = History::default();
        h.apply(&mut q, batch, 0).unwrap();
        let ids = clip_ids(&q);
        assert!(ids.contains(&last), "{ids:?}");
        assert!(!ids.contains(&u32::MAX), "{ids:?}");

        // With that last id already in use, the tail has no successor.
        let mut p = fixture();
        set_first_clip_id(&mut p, last);
        let before = p.clone();
        let err = if ripple {
            paste_ripple_on(&p, 0, &payload, 0.5)
        } else {
            paste_on(&p, 0, &payload, 0.5)
        }
        .unwrap_err();
        assert!(matches!(
            err,
            EditError::Project(ProjectError::IdExhausted("clip", id)) if id == last
        ));
        assert_eq!(p, before, "the planner mutated nothing");
    }
}

#[test]
fn a_gap_paste_past_the_end_allocates_no_id_at_the_ceiling() {
    let last = u32::MAX - 1;
    let payload = Segment::Gap(Gap {
        duration: Seconds::from_integer(1),
    });
    for ripple in [false, true] {
        let mut p = fixture();
        set_first_clip_id(&mut p, last);
        let batch = if ripple {
            paste_ripple_on(&p, 0, &payload, 5.0)
        } else {
            paste_on(&p, 0, &payload, 5.0)
        }
        .expect("a gap payload needs no clip id");
        let mut q = p.clone();
        let mut h = History::default();
        h.apply(&mut q, batch, 0).unwrap();
        let ids = clip_ids(&q);
        assert!(ids.contains(&last), "{ids:?}");
        assert!(!ids.contains(&u32::MAX), "{ids:?}");
    }
}

#[test]
fn a_ripple_paste_desc_names_the_id_it_spent() {
    let last = u32::MAX - 1;
    let mut p = fixture();
    set_first_clip_id(&mut p, last - 1);
    let payload = Segment::Clip(Clip::new(
        0,
        1,
        Seconds::from_integer(0),
        Seconds::from_integer(1),
    ));
    let batch = paste_ripple_on(&p, 0, &payload, 5.0).expect("one fresh id fits");
    assert!(
        batch.desc.contains(&format!("clip #{last} inserted")),
        "{}",
        batch.desc
    );
}

// An overwrite paste that starts inside a blend: the surviving left clip
// reclaims the handle the blend read, so the payload still starts at the
// playhead and no black gap appears inside the cut.
#[test]
fn overwrite_paste_inside_a_blend_extends_the_left_handle() {
    let mut p = fixture();
    let asset = p.media[0].id;
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip {
            id: 1,
            asset,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(2),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
        Segment::Clip(Clip {
            id: 2,
            asset,
            asset_in: Seconds::from_integer(2),
            asset_out: Seconds::from_integer(4),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
    ];
    let mut h = History::default();
    let blend = add_transition_on(
        &p,
        0,
        2.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, blend, 0).unwrap();
    let before = p.timeline.end();
    assert_eq!(p.timeline.video_track().unwrap().segments.len(), 3);

    let batch = paste(&p, &Segment::Clip(clip_by_id(&p, 2)), 1.5).unwrap();
    h.apply(&mut p, batch, 0).unwrap();

    let track = p.timeline.video_track().unwrap();
    assert_eq!(
        p.timeline.end(),
        before,
        "a replace-paste does not shorten the track"
    );
    assert_eq!(track.segments.len(), 3, "{:?}", track.segments);
    assert!(
        matches!(&track.segments[0], Segment::Clip(c) if c.id == 1
            && c.asset_out == Seconds::new(3, 2)),
        "C1 reclaims the blend's tail up to the paste: {:?}",
        track.segments
    );
    assert_eq!(
        track.start_of(1),
        Seconds::new(3, 2),
        "the payload starts at the playhead: {:?}",
        track.segments
    );
    assert!(
        matches!(&track.segments[2], Segment::Clip(c) if c.id == 2
            && c.asset_in == Seconds::new(7, 2)),
        "C2's tail survives: {:?}",
        track.segments
    );
}

/// A paste that *ends* inside a blend: the surviving right clip reclaims the
/// handle its `b` side read, so the tail is picture and the track keeps its
/// length without injecting black.
#[test]
fn overwrite_paste_ending_inside_a_blend_extends_the_right_handle() {
    let mut p = fixture();
    let asset = p.media[0].id;
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip {
            id: 1,
            asset,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(2),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
        Segment::Clip(Clip {
            id: 2,
            asset,
            asset_in: Seconds::from_integer(2),
            asset_out: Seconds::from_integer(4),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
    ];
    let mut h = History::default();
    let blend = add_transition_on(
        &p,
        0,
        2.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, blend, 0).unwrap();
    let before = p.timeline.end();

    // A 1 s payload at 0.5 covers [0.5, 1.5): it ends inside the blend [1,2).
    let one = Segment::Clip(Clip {
        id: 0,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(1),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    });
    let batch = paste(&p, &one, 0.5).unwrap();
    h.apply(&mut p, batch, 0).unwrap();

    let track = p.timeline.video_track().unwrap();
    assert_eq!(
        p.timeline.end(),
        before,
        "a paste ending inside a blend does not shorten the track"
    );
    assert_eq!(track.segments.len(), 3, "{:?}", track.segments);
    assert!(
        matches!(&track.segments[2], Segment::Clip(c) if c.id == 2
            && c.asset_in == Seconds::new(5, 2)),
        "C2 reclaims the blend's head from the paste end: {:?}",
        track.segments
    );
}

/// An overwrite paste (not just a ripple paste) must not accept a yanked
/// transition on its own: it has no adjacent clips to attach to.
#[test]
fn a_standalone_transition_overwrite_is_refused() {
    let mut p = fixture();
    let asset = p.media[0].id;
    p.timeline.video_track_mut().unwrap().segments = vec![crate::testing::clip(1, asset, 0, 2)];
    let mut h = History::default();
    let batch = add_transition_on(
        &p,
        0,
        2.0,
        TransitionKind::FadeBlack,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let blend = p.timeline.video_track().unwrap().segments[1].clone();
    assert!(matches!(
        paste(&p, &blend, 0.0),
        Err(EditError::PasteOrphanTransition)
    ));
}

/// A fade's black side has no handle to reclaim: refuse the overwrite with a
/// message naming the blend rather than injecting black.
#[test]
fn overwrite_inside_a_head_fade_refuses_instead_of_injecting_black() {
    let mut p = clip_pair();
    let asset = p.media[0].id;
    p.timeline.video_track_mut().unwrap().segments = vec![crate::testing::clip(1, asset, 0, 3)];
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
    let payload = Segment::Clip(clip_by_id(&p, 1));
    assert!(
        matches!(
            paste(&p, &payload, 0.5),
            Err(EditError::OverwriteBlend(id)) if id == 2
        ),
        "the head fade's black side cannot supply a handle"
    );
}

// The same half-open boundary as a range: a paste whose end is exactly the
// blend's start covers zero of the blend. `index_at` returns the next segment
// at a boundary, so this used to rebuild the whole transition as a gap.
#[test]
fn overwrite_paste_ending_at_a_blend_start_keeps_the_blend() {
    let mut p = fixture();
    let asset = p.media[0].id;
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip {
            id: 1,
            asset,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(2),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
        Segment::Clip(Clip {
            id: 2,
            asset,
            asset_in: Seconds::from_integer(2),
            asset_out: Seconds::from_integer(4),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
    ];
    let mut h = History::default();
    let blend = add_transition_on(
        &p,
        0,
        2.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, blend, 0).unwrap();
    let before = p.timeline.end();

    // 0.5 s at 0.5 covers [0.5, 1.0): exactly the blend's [1, 2) start.
    let half = Segment::Clip(Clip {
        id: 0,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::new(1, 2),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    });
    let batch = paste(&p, &half, 0.5).unwrap();
    h.apply(&mut p, batch, 0).unwrap();

    let track = p.timeline.video_track().unwrap();
    assert_eq!(p.timeline.end(), before, "the track length holds");
    let Segment::Transition(blend) = &track.segments[2] else {
        panic!("the blend at the boundary survives: {:?}", track.segments);
    };
    let Segment::Clip(prev) = &track.segments[1] else {
        panic!(
            "the pasted clip sits before the blend: {:?}",
            track.segments
        );
    };
    let TransitionSource::Clip { src_in, .. } = &blend.a else {
        panic!("the blend still has its clip side");
    };
    assert_eq!(
        prev.asset_out, *src_in,
        "the surviving a side starts on the new neighbour's out: {:?}",
        track.segments
    );
    assert!(matches!(&track.segments[3], Segment::Clip(c) if c.id == 2));
}

/// The mirror: an overwrite paste that *starts* on a blend's far edge
/// re-anchors the `b` side to the pasted clip's in-point, so the blend does
/// not jump to stale source.
#[test]
fn overwrite_paste_starting_at_a_blend_far_edge_reanchors_the_b() {
    let mut p = fixture();
    let asset = p.media[0].id;
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip {
            id: 1,
            asset,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(2),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
        Segment::Clip(Clip {
            id: 2,
            asset,
            asset_in: Seconds::from_integer(2),
            asset_out: Seconds::from_integer(4),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
    ];
    let mut h = History::default();
    let blend = add_transition_on(
        &p,
        0,
        2.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, blend, 0).unwrap();
    let before = p.timeline.end();

    // 1 s at 2.0 covers [2,3): the blend's far edge is the paste's start.
    let one = Segment::Clip(Clip {
        id: 0,
        asset,
        asset_in: Seconds::from_integer(1),
        asset_out: Seconds::from_integer(2),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    });
    let batch = paste(&p, &one, 2.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();

    let track = p.timeline.video_track().unwrap();
    assert_eq!(p.timeline.end(), before, "the track length holds");
    let Segment::Transition(blend) = &track.segments[1] else {
        panic!("the blend at the boundary survives: {:?}", track.segments);
    };
    let Segment::Clip(next) = &track.segments[2] else {
        panic!("the pasted clip sits after the blend: {:?}", track.segments);
    };
    let TransitionSource::Clip { src_out, .. } = &blend.b else {
        panic!("the blend still has its clip side");
    };
    assert_eq!(
        next.asset_in, *src_out,
        "the surviving b side ends on the new neighbour's in: {:?}",
        track.segments
    );
}

/// A gap payload at a blend boundary cannot supply a handle: refuse instead
/// of leaving the blend's side pointing at overwritten material.
#[test]
fn overwrite_gap_ending_at_a_blend_start_refuses() {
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
            link: None,
        })
    };
    p.timeline.video_track_mut().unwrap().segments = vec![clip(1, 0, 2), clip(2, 2, 4)];
    let blend = add_transition_on(
        &p,
        0,
        2.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    History::default().apply(&mut p, blend, 0).unwrap();

    let gap = Segment::Gap(Gap {
        duration: Seconds::new(1, 2),
    });
    assert!(
        matches!(paste(&p, &gap, 0.5), Err(EditError::Transition)),
        "a gap beside a blend is refused"
    );
}

/// A ripple insert at a blend's far edge re-anchors the `b` side to the new
/// right neighbour (a distinct source in, so the old b cannot coincide).
#[test]
fn ripple_paste_at_a_blend_far_edge_reanchors_the_b() {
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
            link: None,
        })
    };
    p.timeline.video_track_mut().unwrap().segments = vec![clip(1, 0, 2), clip(2, 2, 4)];
    let blend = add_transition_on(
        &p,
        0,
        2.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    History::default().apply(&mut p, blend, 0).unwrap();

    let payload = clip(0, 2, 3);
    let batch = paste_ripple(&p, &payload, 2.0).expect("a handle exists at source 2");
    History::default().apply(&mut p, batch, 0).unwrap();

    let track = p.timeline.video_track().unwrap();
    let Segment::Transition(blend) = &track.segments[1] else {
        panic!("the blend survives: {:?}", track.segments);
    };
    let Segment::Clip(next) = &track.segments[2] else {
        panic!(
            "the inserted clip sits after the blend: {:?}",
            track.segments
        );
    };
    let TransitionSource::Clip {
        src_out,
        asset: side,
        ..
    } = &blend.b
    else {
        panic!("the blend still has its clip side");
    };
    assert_eq!(*side, asset);
    assert_eq!(
        next.asset_in, *src_out,
        "the b side ends on the inserted clip's in: {:?}",
        track.segments
    );
}
