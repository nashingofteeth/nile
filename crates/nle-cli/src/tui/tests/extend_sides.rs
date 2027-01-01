use super::super::actions::clip_edge_under;
use super::super::keys::extend::{
    ExtendPreviewSpec, Side, armed_on_side, flip_target, plan_for_armed, run_commit_action,
};
use super::super::keys::handle_key;
use super::*;
use nle_core::time::Seconds;
use nle_core::{Armed, CommitKind, VideoSettings, clip_span, plan_commit, resolve_armed};

// Adjacent gaps are one region: an internal seam is not armable, region
// edges plan/commit using the whole region's bounds, and an opposite-end
// delete removes the whole region.
#[test]
fn extend_adjacent_gap_region_uses_region_bounds() {
    let mut p = asset_project();
    let a = p.media[0].id;
    let gap = |n: i64| {
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(n),
        })
    };
    let clip = TimelineSegment::Clip(nle_core::Clip {
        id: 1,
        asset: a,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(2),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    });
    p.timeline.tracks[0].segments = vec![gap(1), gap(1), clip];
    assert!(
        resolve_armed(&p, 1.0, 0).is_err(),
        "internal gap seam is not a boundary"
    );
    assert_eq!(armed_on_side(&p, 1.0, Side::Left, 0), None);
    assert_eq!(armed_on_side(&p, 1.0, Side::Right, 0), None);
    assert_eq!(
        armed_on_side(&p, 0.0, Side::Right, 0),
        Some((Armed::GapHead { index: 0 }, 0.0))
    );
    assert_eq!(
        armed_on_side(&p, 2.0, Side::Left, 0),
        Some((Armed::GapTail { index: 0 }, 2.0)),
        "region tail canonicalizes to its first fragment"
    );
    let head = plan_for_armed(&p, Armed::GapHead { index: 1 }, 0.0, 0).unwrap();
    assert_eq!(head.edge_pos, 0.0);
    assert_eq!(head.lo, f64::NEG_INFINITY);
    assert_eq!(head.hi, Some(2.0), "shrink bound is the region end");
    assert!(
        matches!(head.preview, ExtendPreviewSpec::Black { origin } if origin == Seconds::from_integer(0))
    );
    let tail = plan_for_armed(&p, Armed::GapTail { index: 1 }, 2.0, 0).unwrap();
    assert_eq!(tail.edge_pos, 2.0);
    assert_eq!(tail.lo, 0.0, "shrink bound is the region start");
    assert_eq!(
        flip_target(&p, Armed::GapHead { index: 0 }, false, 0),
        Some((Armed::GapTail { index: 0 }, 2.0)),
        "flip uses the region end, not the fragment end"
    );

    let mut app = App::new(p, temp_project_path("t"));
    app.playhead = 2.0;
    let batch = run_commit_action(
        &app,
        &Armed::GapTail { index: 1 },
        CommitKind::Delete,
        false,
    )
    .unwrap();
    app.project.apply(batch, 0).unwrap();
    assert_eq!(app.project.timeline.end(), Seconds::from_integer(2));
    let segs = &app.project.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 1, "the whole gap region was removed: {segs:?}");
    assert!(matches!(&segs[0], TimelineSegment::Clip(c) if c.id == 1));
}

// Any gap (here a middle one) can be armed at either edge and
// extended. The tail ripples/overwrites what follows; the head
// overwrites the preceding segment.
#[test]
fn arm_and_extend_middle_gap() {
    let p = asset_project(); // [C1 0..3][gap 3..5][C2 5..7]
    // `}` (Left) at the gap's end arms its tail; `{` (Right) at its
    // start arms its head — each edge sits at the cut.
    assert_eq!(
        armed_on_side(&p, 5.0, Side::Left, 0),
        Some((Armed::GapTail { index: 1 }, 5.0))
    );
    assert_eq!(
        armed_on_side(&p, 3.0, Side::Right, 0),
        Some((Armed::GapHead { index: 1 }, 3.0))
    );
    // `e` defaults to the gap's head at a clip|gap cut.
    assert_eq!(
        resolve_armed(&p, 3.0, 0),
        Ok((Armed::GapHead { index: 1 }, 3.0))
    );
    assert_eq!(
        resolve_armed(&p, 5.0, 0),
        Ok((Armed::Clip { id: 2, head: true }, 5.0))
    );

    let plan = plan_for_armed(&p, Armed::GapTail { index: 1 }, 5.0, 0).unwrap();
    assert_eq!((plan.lo, plan.hi), (3.0, None), "unbounded");
    assert!(
        matches!(plan.preview, ExtendPreviewSpec::Black { origin } if origin == Seconds::from_integer(3))
    );
    assert_eq!(
        plan_commit(&p, &Armed::GapTail { index: 1 }, 5.0, 9.0, 0),
        Ok(CommitKind::GapTail)
    );

    // Head plan: unbounded leftward (a gap has no material — extending
    // the head inserts space, even past time 0).
    let head = plan_for_armed(&p, Armed::GapHead { index: 1 }, 3.0, 0).unwrap();
    assert_eq!((head.lo, head.hi), (f64::NEG_INFINITY, Some(5.0)));
    assert_eq!(
        plan_commit(&p, &Armed::GapHead { index: 1 }, 3.0, 1.0, 0),
        Ok(CommitKind::GapHead)
    );
    assert_eq!(
        plan_commit(&p, &Armed::GapHead { index: 1 }, 3.0, 3.0, 0),
        Ok(CommitKind::Noop)
    );
    // Committing at a gap's opposite end removes it (ripple), like a
    // delete everywhere else.
    assert_eq!(
        plan_commit(&p, &Armed::GapTail { index: 1 }, 5.0, 3.0, 0),
        Ok(CommitKind::Delete),
        "gap tail walked to its start"
    );
    assert_eq!(
        plan_commit(&p, &Armed::GapHead { index: 1 }, 3.0, 5.0, 0),
        Ok(CommitKind::Delete),
        "gap head walked to its end"
    );
    // Committing that delete ripples the gap shut.
    let mut app = App::new(asset_project(), temp_project_path("t"));
    app.playhead = 3.0;
    let batch = run_commit_action(
        &app,
        &Armed::GapTail { index: 1 },
        CommitKind::Delete,
        false,
    )
    .unwrap();
    app.project.apply(batch, 0).unwrap();
    assert_eq!(
        app.project.timeline.end(),
        Seconds::from_integer(5),
        "gap removed, length shrank"
    );
    assert_eq!(
        app.project.timeline.video_track().unwrap().segments.len(),
        2
    );

    // Head grow to 1.0: clip #1's tail is trimmed, the gap grows left.
    let mut app = App::new(asset_project(), temp_project_path("t"));
    app.playhead = 1.0;
    let batch = run_commit_action(
        &app,
        &Armed::GapHead { index: 1 },
        CommitKind::GapHead,
        false,
    )
    .unwrap();
    assert!(batch.desc.contains("trimmed clip #1"), "{}", batch.desc);
    app.project.apply(batch, 0).unwrap();
    let segs = app.project.timeline.video_track().unwrap().segments.clone();
    assert!(matches!(&segs[0], TimelineSegment::Clip(c) if c.id == 1));
    assert_eq!(
        clip_of(&app.project, 1).duration(),
        Seconds::from_integer(1)
    );
    assert!(matches!(&segs[1], TimelineSegment::Gap(g) if g.duration == Seconds::from_integer(4)));
    assert_eq!(
        app.project.timeline.end(),
        Seconds::from_integer(7),
        "length held"
    );

    // Head grow to 0.0 consumes clip #1 entirely.
    let mut app = App::new(asset_project(), temp_project_path("t"));
    app.playhead = 0.0;
    let batch = run_commit_action(
        &app,
        &Armed::GapHead { index: 1 },
        CommitKind::GapHead,
        false,
    )
    .unwrap();
    app.project.apply(batch, 0).unwrap();
    let segs = app.project.timeline.video_track().unwrap().segments.clone();
    assert!(matches!(&segs[0], TimelineSegment::Gap(g) if g.duration == Seconds::from_integer(5)));
    assert_eq!(app.project.timeline.end(), Seconds::from_integer(7));

    // E (ripple): grow the gap tail to 7 — clip #2 slides right.
    let armed = Armed::GapTail { index: 1 };
    let mut app = App::new(asset_project(), temp_project_path("t"));
    app.playhead = 7.0;
    let batch = run_commit_action(&app, &armed, CommitKind::GapTail, true).unwrap();
    app.project.apply(batch, 0).unwrap();
    let segs = app.project.timeline.video_track().unwrap().segments.clone();
    assert!(matches!(&segs[1], TimelineSegment::Gap(g) if g.duration == Seconds::from_integer(4)));
    assert_eq!(app.project.timeline.end(), Seconds::from_integer(9));
    assert_eq!(
        clip_of(&app.project, 2).duration(),
        Seconds::from_integer(2)
    );

    // e (replace): grow to 7 overwrites clip #2 entirely; length held.
    let mut app = App::new(asset_project(), temp_project_path("t"));
    app.playhead = 7.0;
    let batch = run_commit_action(&app, &armed, CommitKind::GapTail, false).unwrap();
    assert!(batch.desc.contains("absorbed"), "{}", batch.desc);
    app.project.apply(batch, 0).unwrap();
    let segs = app.project.timeline.video_track().unwrap().segments.clone();
    assert!(matches!(&segs[1], TimelineSegment::Gap(g) if g.duration == Seconds::from_integer(4)));
    assert_eq!(
        app.project.timeline.end(),
        Seconds::from_integer(7),
        "length held"
    );
    assert_eq!(segs.len(), 2, "clip #2 replaced by gap");

    // Shrink it to 4: clip #2 slides left (either flag).
    let mut app = App::new(asset_project(), temp_project_path("t"));
    app.playhead = 4.0;
    let batch = run_commit_action(&app, &armed, CommitKind::GapTail, false).unwrap();
    app.project.apply(batch, 0).unwrap();
    let segs = app.project.timeline.video_track().unwrap().segments.clone();
    assert!(matches!(&segs[1], TimelineSegment::Gap(g) if g.duration == Seconds::from_integer(1)));
    assert_eq!(app.project.timeline.end(), Seconds::from_integer(6));
    assert_eq!(
        clip_of(&app.project, 2).duration(),
        Seconds::from_integer(2)
    );
}

// Extending a tail to the adjacent gap's far edge (exactly where the
// next clip starts — where `j` lands, and where 1s `l` steps often
// land) must absorb the now-fully-spanned gap, not call trim_in at the
// boundary and fail with "nothing to trim".
#[test]
fn commit_tail_to_gap_far_edge_absorbs() {
    let p = asset_project(); // [C1 [0..3) src1..4] [gap 2 @3..5] [C2 [5..7)]
    // `e` now defaults to the gap on the right, so arm the clip
    // explicitly with `]` (Left).
    let (tail1, edge) = armed_on_side(&p, 3.0, Side::Left, 0).unwrap();
    assert_eq!(tail1, Armed::Clip { id: 1, head: false });
    assert_eq!(
        plan_commit(&p, &tail1, edge, 5.0, 0),
        Ok(CommitKind::AbsorbTail),
        "the gap's far edge is not 'inside' the gap"
    );
    let mut app = App::new(asset_project(), temp_project_path("t"));
    app.playhead = 5.0;
    let batch = run_commit_action(&app, &tail1, CommitKind::AbsorbTail, false).unwrap();
    app.project.apply(batch, 0).unwrap();
    assert_eq!(clip_of(&app.project, 1).asset_out, Seconds::from_integer(6));
    assert_eq!(app.project.timeline.end(), Seconds::from_integer(7));
    assert_eq!(
        app.project.timeline.video_track().unwrap().segments.len(),
        2,
        "gap absorbed"
    );
}

// Symmetric: a head reaching the adjacent gap's near edge absorbs it.
#[test]
fn commit_head_to_gap_near_edge_absorbs() {
    // [C1 [0..3)] [gap 1 @3..4] [C2 [4..6) src1..3]: one second of head
    // room, enough to reach the gap's near edge at 3.0.
    let mut p = asset_project();
    {
        let segs = &mut p.timeline.video_track_mut().unwrap().segments;
        segs[1] = TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(1),
        });
        segs[2] = TimelineSegment::Clip(nle_core::Clip {
            id: 2,
            asset: 1,
            asset_in: Seconds::from_integer(1),
            asset_out: Seconds::from_integer(3),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        });
    }
    let (head2, edge) = resolve_armed(&p, 4.0, 0).unwrap();
    assert_eq!(head2, Armed::Clip { id: 2, head: true });
    assert_eq!(
        plan_commit(&p, &head2, edge, 3.0, 0),
        Ok(CommitKind::AbsorbHead)
    );
    let mut app = App::new(p, temp_project_path("t"));
    app.playhead = 3.0;
    let batch = run_commit_action(&app, &head2, CommitKind::AbsorbHead, false).unwrap();
    app.project.apply(batch, 0).unwrap();
    assert_eq!(clip_of(&app.project, 2).asset_in, Seconds::from_integer(0));
    assert_eq!(app.project.timeline.end(), Seconds::from_integer(6));
    assert_eq!(
        app.project.timeline.video_track().unwrap().segments.len(),
        2
    );
}

// `]` / `[` pick the clip on the left (ends at the cut) or right (starts
// at it). A gap side has no clip.
#[test]
fn armed_on_side_picks_clip_by_side() {
    let mut p = asset_project();
    p.timeline.video_track_mut().unwrap().segments.remove(1); // C1 | C2 cut
    assert_eq!(
        armed_on_side(&p, 3.0, Side::Left, 0),
        Some((Armed::Clip { id: 1, head: false }, 3.0)),
        "] is the clip ending at the cut"
    );
    assert_eq!(
        armed_on_side(&p, 3.0, Side::Right, 0),
        Some((Armed::Clip { id: 2, head: true }, 3.0)),
        "[ is the clip starting at the cut"
    );
    // Against a gap, the gap's head is armed from the right and its tail from
    // the left.
    let q = asset_project(); // [C1] [gap] [C2]
    assert_eq!(
        armed_on_side(&q, 3.0, Side::Left, 0),
        Some((Armed::Clip { id: 1, head: false }, 3.0))
    );
    assert_eq!(
        armed_on_side(&q, 3.0, Side::Right, 0),
        Some((Armed::GapHead { index: 1 }, 3.0)),
        "gap on the right arms the gap head"
    );
    assert_eq!(
        armed_on_side(&q, 5.0, Side::Right, 0),
        Some((Armed::Clip { id: 2, head: true }, 5.0))
    );
    assert_eq!(
        armed_on_side(&q, 5.0, Side::Left, 0),
        Some((Armed::GapTail { index: 1 }, 5.0)),
        "gap on the left arms the gap"
    );
    // Nothing at a non-boundary.
    assert_eq!(armed_on_side(&q, 1.0, Side::Left, 0), None);
}

// The key handler's `[`/`]` → `Side` mapping: at the clip|gap cut `[` opens
// the gap's right (head) side and `]` the clip's left (tail) side. Swapping
// the two key arms leaves every direct `armed_on_side` test green, so this
// goes through `handle_key`.
#[test]
fn brackets_arm_the_documented_side() {
    // [gap 0–1][#1 1–3][gap 3–4][#2 4–6], playhead on the second cut.
    let mut p = asset_project();
    let a = p.media[0].id;
    let clip = |id, out: i64| {
        TimelineSegment::Clip(nle_core::Clip {
            id,
            asset: a,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(out),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    p.timeline.tracks[0].segments = vec![
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(1),
        }),
        clip(1, 2), // 1..3
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(1),
        }), // 3..4
        clip(2, 2), // 4..6
    ];
    p.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    // A bounded gap head preview asks for a black cache file; a pre-made
    // cache hit keeps `ensure_black_file` off ffmpeg in the test.
    let path = temp_project_path("bracket-sides");
    let black = nle_store::state::cache_dir(&path).join("black");
    std::fs::create_dir_all(&black).unwrap();
    std::fs::write(black.join("320x240_30_1.mp4"), b"stub").unwrap();

    let fake = FakeMpv::new();
    let mut app = App::new(p.clone(), path.clone());
    app.loaded = true;
    app.playhead = 3.0;
    handle_key(&mut app, &fake, key('{'));
    assert!(
        matches!(&app.mode, Mode::Extend(st)
            if st.armed == Armed::GapHead { index: 2 } && st.edge_pos == 3.0),
        "`{{` arms the gap on the right: {:?} ({})",
        app.mode,
        app.message
    );

    let mut app = App::new(p, path);
    app.loaded = true;
    app.playhead = 3.0;
    handle_key(&mut app, &fake, key('}'));
    assert!(
        matches!(&app.mode, Mode::Extend(st)
            if st.armed == Armed::Clip { id: 1, head: false } && st.edge_pos == 3.0),
        "`}}` arms the clip on the left: {:?} ({})",
        app.mode,
        app.message
    );
}

// A blend's far end is the neighbour's real edge: `]` at its end arms the
// preceding clip's tail there (not "no clip ends here"), and `[` at its
// start arms the following clip's head there.
#[test]
fn armed_on_side_reads_a_blends_far_edge() {
    let p = blend_pair(); // C1 0..2 · blend 2..3 · C2 3..5
    assert_eq!(
        armed_on_side(&p, 3.0, Side::Left, 0),
        Some((Armed::Clip { id: 1, head: false }, 3.0)),
        "`]` at the blend's end is C1's real tail"
    );
    assert_eq!(
        armed_on_side(&p, 2.0, Side::Right, 0),
        Some((Armed::Clip { id: 2, head: true }, 2.0)),
        "`[` at the blend's start is C2's real head"
    );
    // The near edges still name the adjacent clip; entering the mode
    // hops to the far end (`blend_far_end`).
    assert_eq!(
        armed_on_side(&p, 2.0, Side::Left, 0),
        Some((Armed::Clip { id: 1, head: false }, 2.0))
    );
    assert_eq!(
        armed_on_side(&p, 3.0, Side::Right, 0),
        Some((Armed::Clip { id: 2, head: true }, 3.0))
    );
}

// The same bound at 2×: the source room is divided by the rate *before* the
// one blend-duration (timeline seconds) reservation is taken. The 1× fixture
// cannot tell the two orders apart.
#[test]
fn plan_bounds_beside_a_2x_blend_scale_the_source_room() {
    let mut p = asset_project();
    let a = p.media[0].id;
    let clip = |id| {
        TimelineSegment::Clip(nle_core::Clip {
            id,
            asset: a,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(4),
            speed: Seconds::from_integer(2),
            effects: Vec::new(),
            link: None,
        })
    };
    p.timeline.tracks[0].segments = vec![clip(1), clip(2)];
    let batch = edit::add_transition_on(
        &p,
        0,
        2.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    edit::History::default().apply(&mut p, batch, 0).unwrap();

    // Extend arms the blend's far edge (2.0), not the clip's visible end (1.0).
    let tail = plan_for_armed(&p, Armed::Clip { id: 1, head: false }, 2.0, 0).unwrap();
    assert_eq!(
        tail.hi,
        Some(4.0),
        "source room (10 - 2) / 2 less the 1 s blend"
    );

    let mut app = App::new(p.clone(), temp_project_path("blend-plan-2x"));
    app.loaded = true;
    let armed = Armed::Clip { id: 1, head: false };
    app.playhead = 4.0;
    let kind = plan_commit(&app.project, &armed, 2.0, app.playhead, 0).unwrap();
    assert!(
        run_commit_action(&app, &armed, kind, true).is_ok(),
        "the advertised 2× bound commits"
    );
    app.playhead = 4.0 + 1.0 / 30.0;
    let kind = plan_commit(&app.project, &armed, 2.0, app.playhead, 0).unwrap();
    assert!(
        run_commit_action(&app, &armed, kind, true).is_err(),
        "one frame past the bound refuses"
    );
}

// The plan must not advertise a target the commit's `ensure_blend_fits`
// refuses: moving a blend side consumes one blend-duration of source.
#[test]
fn plan_bounds_beside_a_blend_leave_room_for_the_shifted_side() {
    let p = blend_pair(); // C1 src 0..2 · blend 2..3 · C2 src 1..3, 10 s asset
    let tail = plan_for_armed(&p, Armed::Clip { id: 1, head: false }, 3.0, 0).unwrap();
    assert_eq!(tail.hi, Some(9.0), "10 - aout 2 - blend 1");

    let mut app = App::new(p.clone(), temp_project_path("blend-plan"));
    app.loaded = true;
    let armed = Armed::Clip { id: 1, head: false };
    app.playhead = 9.0;
    let kind = plan_commit(&app.project, &armed, 3.0, app.playhead, 0).unwrap();
    assert!(
        run_commit_action(&app, &armed, kind, true).is_ok(),
        "the advertised tail bound commits"
    );
    app.playhead = 9.0 + 1.0 / 30.0;
    let kind = plan_commit(&app.project, &armed, 3.0, app.playhead, 0).unwrap();
    assert!(
        run_commit_action(&app, &armed, kind, true).is_err(),
        "one frame past the bound refuses"
    );

    let head = plan_for_armed(&p, Armed::Clip { id: 2, head: true }, 2.0, 0).unwrap();
    assert_eq!(
        head.lo, 3.0,
        "the blend needs the only 1 s before C2's in-point"
    );
    let armed = Armed::Clip { id: 2, head: true };
    app.playhead = 2.0 - 1.0 / 30.0;
    let kind = plan_commit(&app.project, &armed, 2.0, app.playhead, 0).unwrap();
    assert!(
        run_commit_action(&app, &armed, kind, true).is_err(),
        "a target below the blend bound refuses"
    );
}

// Entering from either edge of a blend arms the same real edge, and the
// preview maps the material there: a tail at the blend's end reads
// `a.src_out`, a head at its start `b.src_in` (it used to be one blend
// length off, so the monitor showed the wrong frame).
#[test]
fn brackets_from_either_blend_edge_arm_the_same_neighbour() {
    let fake = FakeMpv::new();
    for (pos, k, armed, edge, off) in [
        (
            2.0,
            '}',
            Armed::Clip { id: 1, head: false },
            3.0,
            Seconds::from_integer(0),
        ),
        (
            3.0,
            '}',
            Armed::Clip { id: 1, head: false },
            3.0,
            Seconds::from_integer(0),
        ),
        (
            2.0,
            '{',
            Armed::Clip { id: 2, head: true },
            2.0,
            Seconds::from_integer(2),
        ),
        (
            3.0,
            '{',
            Armed::Clip { id: 2, head: true },
            2.0,
            Seconds::from_integer(2),
        ),
    ] {
        let mut app = App::new(blend_pair(), temp_project_path("blend-brackets"));
        app.loaded = true;
        app.playhead = pos;
        handle_key(&mut app, &fake, key(k));
        match &app.mode {
            Mode::Extend(st) => {
                assert_eq!((st.armed, st.edge_pos), (armed, edge), "{k} at {pos}");
                assert_eq!(st.preview_off, off, "{k} at {pos}: preview source");
            }
            _ => panic!("{k} at {pos} did not enter: {}", app.message),
        }
    }
}

// Switching sides inside extend mode applies the same hop: from the
// blend's end, `[` arms the following clip's head at the blend's start.
#[test]
fn switching_sides_at_a_blend_end_lands_on_the_real_edge() {
    let fake = FakeMpv::new();
    let mut app = App::new(blend_pair(), temp_project_path("blend-switch"));
    app.loaded = true;
    app.playhead = 2.0;
    handle_key(&mut app, &fake, key('}')); // C1 tail at the blend's end
    assert!(matches!(
        &app.mode,
        Mode::Extend(st) if st.armed == Armed::Clip { id: 1, head: false }
    ));
    handle_key(&mut app, &fake, key('[')); // C2 head at the blend's start
    assert!(
        matches!(
            &app.mode,
            Mode::Extend(st)
                if st.armed == Armed::Clip { id: 2, head: true } && st.edge_pos == 2.0
        ),
        "{:?} — {}",
        app.mode,
        app.message
    );
}

// `<` / `>` (and `,` / `.`): head/tail of the clip under the playhead.
#[test]
fn clip_edge_under_finds_head_and_tail() {
    let p = asset_project(); // C1 [0..3), gap [3..5), C2 [5..7)
    assert_eq!(clip_edge_under(&p, 1.0, true, 0), Some((1, 0.0)));
    assert_eq!(clip_edge_under(&p, 1.0, false, 0), Some((1, 3.0)));
    assert_eq!(clip_edge_under(&p, 6.0, true, 0), Some((2, 5.0)));
    assert_eq!(clip_edge_under(&p, 6.0, false, 0), Some((2, 7.0)));
    assert_eq!(clip_edge_under(&p, 4.0, true, 0), None, "in a gap");
}

// Extend mode: flipping the armed edge of the SAME clip re-plans its
// range against that end (no clip change).
#[test]
fn flip_extend_edge_replans_same_clip() {
    let p = asset_project(); // C2 [5..7) src 0..2, asset 10s
    let (s, e) = clip_span(&p, 2, 0).unwrap();
    assert_eq!((s, e), (5.0, 7.0));
    // head -> tail: range becomes [start, end + tail room]
    let tail = plan_for_armed(&p, Armed::Clip { id: 2, head: false }, e, 0).unwrap();
    assert_eq!(tail.lo, 5.0);
    assert_eq!(tail.hi, Some(15.0)); // 7 + (10 - 2)
    // tail -> head: range becomes [start - head room, end]
    let head = plan_for_armed(&p, Armed::Clip { id: 2, head: true }, s, 0).unwrap();
    assert_eq!(head.lo, 5.0); // src in is 0: no head room
    assert_eq!(head.hi, Some(7.0));
}

// `<` / `>` flip either end of a clip or a gap.
#[test]
fn flip_target_covers_clips_and_gaps() {
    let p = asset_project(); // [C1 0..3][gap 3..5][C2 5..7]
    assert_eq!(
        flip_target(&p, Armed::Clip { id: 1, head: false }, true, 0),
        Some((Armed::Clip { id: 1, head: true }, 0.0))
    );
    assert_eq!(
        flip_target(&p, Armed::Clip { id: 1, head: true }, false, 0),
        Some((Armed::Clip { id: 1, head: false }, 3.0))
    );
    assert_eq!(
        flip_target(&p, Armed::GapHead { index: 1 }, false, 0),
        Some((Armed::GapTail { index: 1 }, 5.0))
    );
    assert_eq!(
        flip_target(&p, Armed::GapTail { index: 1 }, true, 0),
        Some((Armed::GapHead { index: 1 }, 3.0))
    );
    // Leading gap head flips to its tail.
    let mut s = asset_project();
    s.timeline.video_track_mut().unwrap().segments.insert(
        0,
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(2),
        }),
    );
    assert_eq!(
        flip_target(&s, Armed::GapHead { index: 0 }, false, 0),
        Some((Armed::GapTail { index: 0 }, 2.0))
    );
}

#[test]
fn commit_at_opposite_end_deletes_armed_clip() {
    // [C1 [0..3)] [gap [3..5)] [C2 [5..7)] [C3 [7..9)]: arm the head of
    // #2 at 5.0, walk to its far end (7.0), commit. #2 is consumed, so
    // #2 goes and the follower #3 survives — not the other way round.
    let mut p = asset_project();
    p.timeline
        .video_track_mut()
        .unwrap()
        .segments
        .push(TimelineSegment::Clip(nle_core::Clip {
            id: 3,
            asset: 1,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(2),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }));
    let mut app = App::new(p, temp_project_path("t"));
    let head2 = Armed::Clip { id: 2, head: true };
    assert_eq!(
        plan_commit(&app.project, &head2, 5.0, 7.0, 0),
        Ok(CommitKind::Delete)
    );
    app.playhead = 7.0;
    let batch = run_commit_action(&app, &head2, CommitKind::Delete, false).unwrap();
    app.project.apply(batch, 0).unwrap();
    let ids: Vec<u32> = app
        .project
        .timeline
        .video_track()
        .unwrap()
        .segments
        .iter()
        .filter_map(|s| match s {
            TimelineSegment::Clip(c) => Some(c.id),
            TimelineSegment::Gap(_)
            | TimelineSegment::Transition(_)
            | TimelineSegment::Text(_)
            | TimelineSegment::Adjustment(_)
            | TimelineSegment::Sequence(_) => None,
        })
        .collect();
    assert_eq!(ids, vec![1, 3], "armed #2 removed, follower #3 kept");
    assert_eq!(app.project.timeline.end(), Seconds::from_integer(9));

    // Ripple flag closes the removed clip instead of leaving a gap.
    let mut app2 = App::new(asset_project(), temp_project_path("t"));
    app2.playhead = 7.0;
    let batch = run_commit_action(&app2, &head2, CommitKind::Delete, true).unwrap();
    app2.project.apply(batch, 0).unwrap();
    let end = app2.project.timeline.end();
    assert!(end < Seconds::from_integer(7), "shrank: {end}");
}

// Entering extend mode at a clip|transition cut hops to the blend's far
// end — the transition is part of the clip.
#[test]
fn extend_mode_hops_over_a_blend() {
    // Clip|clip blend, arming the left clip: its real tail is the blend's
    // far end. Both sides are material, so no black preview/ffmpeg here (a
    // unit test must not shell out — CI may have no binary on PATH).
    let mut app = App::new(blend_pair(), temp_project_path("extend-blend"));
    app.loaded = true;
    app.playhead = 2.0; // the blend's start
    let fake = FakeMpv::new();
    app.notice_writes = 0;
    handle_key(&mut app, &fake, key('}')); // C1 tail: hop to 3.0
    assert!(
        matches!(&app.mode, Mode::Extend(st) if st.edge_pos == 3.0),
        "expected extend mode at the blend's far end; message = {:?}",
        app.message
    );
    assert!(app.message.contains("blend"), "{}", app.message);
    assert!(
        app.notice_writes > 0,
        "the appended hop notice used set_message"
    );
}

// `]` / `[` on a text's edge refuses typed: extend is a source operation, so
// the bracket must not arm the text as a gap ("gap vanished").
#[test]
fn extend_brackets_on_a_text_refuse_typed() {
    use nle_core::timeline::{TextSegment, TextStyle};
    let mut p = asset_project(); // [Clip #1 0..3][Gap 3..5][Clip #2 5..7]
    p.timeline.video_track_mut().unwrap().segments[1] = TimelineSegment::Text(TextSegment {
        id: 10,
        duration: Seconds::from_integer(2),
        text: "T".into(),
        style: TextStyle::default(),
    });
    assert_eq!(
        armed_on_side(&p, 5.0, Side::Left, 0),
        None,
        "a text on the left is not a gap to arm"
    );
    assert_eq!(
        armed_on_side(&p, 3.0, Side::Right, 0),
        None,
        "a text on the right is not a gap to arm"
    );
    let mut app = App::new(p.clone(), temp_project_path("extend-text-bracket"));
    app.loaded = true;
    let fake = FakeMpv::new();
    app.playhead = 5.0; // `}` (Left) sees the text ending here
    handle_key(&mut app, &fake, key('}'));
    assert!(
        app.message.contains("can't be extended"),
        "typed refusal expected, got {:?}",
        app.message
    );
    app.playhead = 3.0; // `{` (Right) sees the text starting here
    handle_key(&mut app, &fake, key('{'));
    assert!(
        app.message.contains("can't be extended"),
        "typed refusal expected, got {:?}",
        app.message
    );
}
