//! Master-track sync across blends: the addressed span and far-edge inserts.

use super::*;
use crate::edit::SyncPlan;

/// Two assets, a base track whose middle clip borders a dissolve, and an
/// overlay/audio track that must keep its content aligned. The probe's s17
/// fixture (`timeline-probe-multitrack`).
fn transition_delete_project(with_transition: bool) -> (Project, usize, usize) {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (v1, _) = p
        .add_asset("/media/v1.mp4".into(), probe_report("10"))
        .expect("asset");
    let (v2, _) = p
        .add_asset("/media/v2.mp4".into(), probe_report("10"))
        .expect("asset");
    let clip = |id, asset, ain: i64, aout: i64| {
        Segment::Clip(Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(ain),
            asset_out: Seconds::from_integer(aout),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    p.timeline.video_track_mut().unwrap().segments = vec![
        clip(1, v1, 0, 6),
        clip(2, v2, 0, 6),
        clip(3, v1, 0, 6),
        clip(4, v2, 0, 6),
    ];
    // An overlay starting mid-base and lasting past the deleted boundary.
    let vi = p.timeline.add_track(TrackKind::Video);
    p.timeline.track_mut(vi).unwrap().segments = vec![
        Segment::Gap(Gap {
            duration: Seconds::from_integer(2),
        }),
        clip(6, v1, 0, 6),
    ];
    let ai = p.timeline.add_track(TrackKind::Audio);
    p.timeline.track_mut(ai).unwrap().segments = vec![clip(7, v1, 0, 6)];

    if with_transition {
        let batch =
            edit::add_transition(&p, 0, 12.0, TransitionKind::Dissolve, Seconds::new(12, 30))
                .expect("a 0.4 s dissolve at B/C");
        History::default().apply(&mut p, batch, 0).unwrap();
    }
    (p, vi, ai)
}

#[test]
fn a_ripple_delete_beside_a_blend_aligns_every_track_by_content() {
    // Both the stable `--clip` addressee and the TUI `D` playhead addressee
    // resolve the same deletion; both must remove the same span on every
    // track even when the blend restores the follower's borrowed handle.
    for target in [Target::Clip(2), Target::At(6.0)] {
        for with_transition in [true, false] {
            let (mut p, vi, ai) = transition_delete_project(with_transition);
            let mut h = History::default();
            let mut reg = None;
            let out = run_action(
                &mut p,
                &mut h,
                &mut reg,
                &Action::Delete {
                    track: 0,
                    target,
                    ripple: true,
                },
                6.0,
            )
            .expect("the ripple delete succeeds");
            assert!(
                !out.desc.contains("sync skipped"),
                "the sync was planned, not skipped: {}",
                out.desc
            );

            let base = &p.timeline.video_track().unwrap().segments;
            // A, the restored C (its borrowed head is back), D.
            assert_eq!(base.len(), 3, "{target:?}: {base:?}");
            assert!(
                matches!(&base[0], Segment::Clip(c) if c.id == 1 && c.duration() == Seconds::from_integer(6))
            );
            assert!(
                matches!(&base[1], Segment::Clip(c) if c.id == 3
                    && c.asset_in == Seconds::from_integer(0)
                    && c.duration() == Seconds::from_integer(6)),
                "{target:?}: C restore: {base:?}"
            );
            assert_eq!(
                p.timeline.track(vi).unwrap().start_of(1),
                Seconds::from_integer(2),
                "{target:?} (transition {with_transition}): the overlay keeps its start"
            );
            assert!(
                matches!(&p.timeline.track(vi).unwrap().segments[1], Segment::Clip(c)
                    if c.asset_in == Seconds::from_integer(0)
                        && c.asset_out == Seconds::from_integer(4)
                        && c.duration() == Seconds::from_integer(4)),
                "{target:?} (transition {with_transition}): the overlay loses [6, 11.6): {:?}",
                p.timeline.track(vi).unwrap().segments
            );
            assert!(
                matches!(&p.timeline.track(ai).unwrap().segments[..], [Segment::Clip(c)]
                    if c.duration() == Seconds::from_integer(6)),
                "{target:?} (transition {with_transition}): the audio stays put: {:?}",
                p.timeline.track(ai).unwrap().segments
            );
        }
    }
}

/// An edge fade belongs to the clip it fades: a ripple delete of that clip
/// removes the blend's span too, and the other tracks must lose the whole
/// `[0, 6)` (F02.1), not just the clip's 5.6 s visible part.
#[test]
fn an_edge_fade_ripple_delete_removes_its_span_from_every_track() {
    for head in [true, false] {
        let mut p = Project::new();
        p.fps = Some(Seconds::from_integer(30));
        let (asset, _) = p
            .add_asset("/media/red.mp4".into(), probe_report("10"))
            .expect("asset");
        let clip = |id, ain, aout| {
            Segment::Clip(Clip {
                id,
                asset,
                asset_in: Seconds::from_integer(ain),
                asset_out: Seconds::from_integer(aout),
                speed: Seconds::from_integer(1),
                effects: Vec::new(),
                link: None,
            })
        };
        p.timeline.video_track_mut().unwrap().segments = vec![clip(1, 0, 6)];
        let vi = p.timeline.add_track(TrackKind::Video);
        p.timeline.track_mut(vi).unwrap().segments = vec![clip(6, 0, 8)];
        let at = if head { 0.0 } else { 6.0 };
        let batch =
            edit::add_transition(&p, 0, at, TransitionKind::FadeBlack, Seconds::new(12, 30))
                .expect("an edge fade");
        History::default().apply(&mut p, batch, 0).unwrap();
        assert_eq!(
            p.timeline.video_track().unwrap().end(),
            Seconds::from_integer(6)
        );

        let mut h = History::default();
        let mut reg = None;
        let out = run_action(
            &mut p,
            &mut h,
            &mut reg,
            &Action::Delete {
                track: 0,
                target: Target::Clip(1),
                ripple: true,
            },
            0.0,
        )
        .expect("the edge-fade delete succeeds");
        assert!(!out.desc.contains("sync skipped"), "{}", out.desc);
        assert!(
            p.timeline.video_track().unwrap().segments.is_empty(),
            "head={head}: the base removed the clip and its fade"
        );

        let overlay = &p.timeline.track(vi).unwrap().segments;
        assert!(
            matches!(&overlay[..], [Segment::Clip(c)]
                if c.asset_in == Seconds::from_integer(6)
                    && c.asset_out == Seconds::from_integer(8)
                    && c.duration() == Seconds::from_integer(2)),
            "head={head}: the overlay lost [0, 6), not [0.4, 6): {overlay:?}"
        );
        assert_eq!(
            p.timeline.track(vi).unwrap().start_of(0),
            Seconds::from_integer(0)
        );
    }
}

/// A paste past the media end is clamped by the base; the sync must ripple the
/// clamped 6 s, not the payload's nominal 6.5 s (F02.2).
#[test]
fn a_clamped_base_paste_ripples_its_effective_length() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (asset, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("6"))
        .expect("asset");
    let clip = |id, ain, aout| {
        Segment::Clip(Clip {
            id,
            asset,
            asset_in: ain,
            asset_out: aout,
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    p.timeline.video_track_mut().unwrap().segments =
        vec![clip(1, Seconds::from_integer(0), Seconds::from_integer(3))];
    let vi = p.timeline.add_track(TrackKind::Video);
    p.timeline.track_mut(vi).unwrap().segments =
        vec![clip(6, Seconds::from_integer(0), Seconds::from_integer(6))];

    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Paste {
            track: 0,
            at: 3.0,
            ripple: true,
            segment: Some(clip(0, Seconds::from_integer(0), Seconds::new(13, 2))),
        },
        3.0,
    )
    .expect("the paste clamps to the media end");

    assert_eq!(
        p.timeline.video_track().unwrap().end(),
        Seconds::from_integer(9),
        "the base grew by the clamped 6 s"
    );
    let overlay = &p.timeline.track(vi).unwrap().segments;
    assert!(
        matches!(&overlay[..], [Segment::Clip(a), Segment::Gap(g), Segment::Clip(b)]
            if a.asset_out == Seconds::from_integer(3)
                && g.duration == Seconds::from_integer(6)
                && b.asset_in == Seconds::from_integer(3)),
        "the sync gap is the clamped 6 s: {overlay:?}"
    );
    assert_eq!(
        p.timeline.track(vi).unwrap().start_of(2),
        Seconds::from_integer(9),
        "the overlay's tail moved by 6 s, not 6.5"
    );
}

/// A sub-frame payload is dropped by the frame clamp in the base, so no track
/// may ripple a sliver and the action is not a change (F02.2).
#[test]
fn a_sub_frame_base_paste_leaves_every_track_untouched() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (asset, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("6"))
        .expect("asset");
    let clip = |id, ain, aout| {
        Segment::Clip(Clip {
            id,
            asset,
            asset_in: ain,
            asset_out: aout,
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    p.timeline.video_track_mut().unwrap().segments =
        vec![clip(1, Seconds::from_integer(0), Seconds::from_integer(3))];
    let vi = p.timeline.add_track(TrackKind::Video);
    p.timeline.track_mut(vi).unwrap().segments =
        vec![clip(6, Seconds::from_integer(0), Seconds::from_integer(6))];
    let base_before = p.timeline.video_track().unwrap().segments.clone();
    let overlay_before = p.timeline.track(vi).unwrap().segments.clone();

    let mut h = History::default();
    let mut reg = None;
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Paste {
            track: 0,
            at: 3.0,
            ripple: true,
            segment: Some(clip(0, Seconds::from_integer(0), Seconds::new(1, 100))),
        },
        3.0,
    )
    .expect("a dropped paste is not an error");
    assert!(!out.changed, "{}", out.desc);
    assert_eq!(
        p.timeline.video_track().unwrap().segments,
        base_before,
        "the base is untouched"
    );
    assert_eq!(
        p.timeline.track(vi).unwrap().segments,
        overlay_before,
        "no track rippled a sliver"
    );
    assert_eq!(h.depth(), 0, "no phantom history entry");
}

/// A far-edge gap insert absorbed by a gap ending at the blend start grows the
/// base at that earlier gap end; the sync must insert there too, not at the
/// raw far edge (F02.4).
#[test]
fn a_far_edge_insert_after_a_gap_before_the_blend_grows_at_the_gap_end() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (asset, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    let clip = |id, ain: i64, aout: i64| {
        Segment::Clip(Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(ain),
            asset_out: Seconds::from_integer(aout),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    // Base: [A 0..4][gap 4..6][fade 6..6.4][B 6.4..10]. The gap ends at the
    // blend start, so the far-edge insert at 6.4 grows that gap from 6.
    p.timeline.video_track_mut().unwrap().segments = vec![
        clip(1, 0, 4),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(2),
        }),
        clip(2, 0, 4),
    ];
    let blend =
        edit::add_transition(&p, 0, 6.0, TransitionKind::FadeBlack, Seconds::new(12, 30)).unwrap();
    History::default().apply(&mut p, blend, 0).unwrap();
    let vi = p.timeline.add_track(TrackKind::Video);
    p.timeline.track_mut(vi).unwrap().segments = vec![clip(6, 0, 10)];

    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::InsertGap {
            track: 0,
            at: 6.4,
            len: GapLen::Frames(30),
        },
        6.4,
    )
    .unwrap();

    let overlay = &p.timeline.track(vi).unwrap().segments;
    assert!(
        matches!(&overlay[..], [Segment::Clip(a), Segment::Gap(g), Segment::Clip(b)]
            if a.asset_out == Seconds::from_integer(6)
                && g.duration == Seconds::from_integer(1)
                && b.asset_in == Seconds::from_integer(6)),
        "the overlay gap sits at the effective base growth point 6 s: {overlay:?}"
    );
    assert_eq!(
        p.timeline.track(vi).unwrap().start_of(1),
        Seconds::from_integer(6),
        "not the raw far edge at 6.4 s"
    );
    assert_eq!(
        p.timeline.track(vi).unwrap().start_of(2),
        Seconds::from_integer(7)
    );
}

#[test]
fn a_range_extract_beside_a_blend_syncs_by_the_range_span() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    let (b, _) = p
        .add_asset("/media/blue.mp4".into(), probe_report("10"))
        .expect("asset");
    let clip = |id, asset, ain: i64, aout: i64| {
        Segment::Clip(Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(ain),
            asset_out: Seconds::from_integer(aout),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    p.timeline.video_track_mut().unwrap().segments = vec![clip(1, a, 0, 2), clip(2, b, 0, 2)];
    let blend = edit::add_transition(
        &p,
        0,
        2.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .expect("dissolve");
    History::default().apply(&mut p, blend, 0).unwrap();
    let vi = p.timeline.add_track(TrackKind::Video);
    p.timeline.track_mut(vi).unwrap().segments = vec![clip(6, a, 0, 4)];

    let mut h = History::default();
    let mut reg = None;
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::DeleteRange {
            track: 0,
            start: 0,
            end: 1,
            ripple: true,
        },
        0.0,
    )
    .expect("the range extract succeeds");
    assert!(out.changed, "{}", out.desc);
    assert!(!out.desc.contains("sync skipped"), "{}", out.desc);
    // The base restored clip #2 to [0,2), a net -1 s.
    let base = &p.timeline.video_track().unwrap().segments;
    assert_eq!(base.len(), 1, "{base:?}");
    assert!(
        matches!(&base[0], Segment::Clip(c) if c.id == 2 && c.duration() == Seconds::from_integer(2))
    );
    // The overlay must lose the same [0,1) span, keeping its tail at 0..3.
    let overlay = &p.timeline.track(vi).unwrap().segments;
    assert!(
        matches!(&overlay[..], [Segment::Clip(c)]
            if c.id == 7
                && c.asset_in == Seconds::from_integer(1)
                && c.asset_out == Seconds::from_integer(4)
                && c.duration() == Seconds::from_integer(3)),
        "the overlay loses [0,1), not the tail: {overlay:?}"
    );
    assert_eq!(
        p.timeline.track(vi).unwrap().start_of(0),
        Seconds::from_integer(0)
    );
}

#[test]
fn a_range_extract_with_unrestored_left_blend_syncs_the_removed_span() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (asset, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    let clip = |id, ain: i64, aout: i64| {
        Segment::Clip(Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(ain),
            asset_out: Seconds::from_integer(aout),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    // A head fade has no left neighbour to restore, so [Transition, clip]
    // removes the whole 6 s span; the overlay must lose [0,6), not a shifted
    // window derived only from the clip start.
    p.timeline.video_track_mut().unwrap().segments = vec![clip(1, 0, 6)];
    let fade = edit::add_transition(&p, 0, 0.0, TransitionKind::FadeBlack, Seconds::new(12, 30))
        .expect("head fade");
    History::default().apply(&mut p, fade, 0).unwrap();
    let vi = p.timeline.add_track(TrackKind::Video);
    p.timeline.track_mut(vi).unwrap().segments = vec![clip(6, 0, 8)];
    let old_end = p.timeline.video_track().unwrap().end();

    let mut h = History::default();
    let mut reg = None;
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::DeleteRange {
            track: 0,
            start: 1,
            end: 1,
            ripple: true,
        },
        0.0,
    )
    .expect("the range extract succeeds");
    assert!(out.changed, "{}", out.desc);
    assert!(!out.desc.contains("sync skipped"), "{}", out.desc);
    assert!(
        p.timeline.video_track().unwrap().segments.is_empty(),
        "the head fade and its clip were removed"
    );
    let overlay = &p.timeline.track(vi).unwrap().segments;
    assert!(
        matches!(&overlay[..], [Segment::Clip(c)]
            if c.id == 7
                && c.asset_in == old_end
                && c.asset_out == Seconds::from_integer(8)
                && c.duration() == Seconds::from_integer(2)),
        "the overlay loses [0,{old_end}): {overlay:?}"
    );
}

#[test]
fn a_synced_insert_at_a_blend_far_edge_moves_the_blend_with_its_clip() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    let clip = |id| {
        Segment::Clip(Clip {
            id,
            asset: a,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(6),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    p.timeline.video_track_mut().unwrap().segments = vec![clip(1), clip(2)];
    let vi = p.timeline.add_track(TrackKind::Video);
    p.timeline.track_mut(vi).unwrap().segments = vec![clip(6), clip(7)];
    let blend =
        edit::add_transition(&p, vi, 6.0, TransitionKind::Dissolve, Seconds::new(12, 30)).unwrap();
    History::default().apply(&mut p, blend, 0).unwrap();
    let before = p.timeline.track(vi).unwrap().segments.clone();

    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::InsertGap {
            track: 0,
            at: 6.0,
            len: GapLen::Frames(30),
        },
        6.0,
    )
    .unwrap();

    let overlay = p.timeline.track(vi).unwrap();
    let trans = overlay
        .segments
        .iter()
        .position(|s| matches!(s, Segment::Transition(_)))
        .expect("the overlay blend survives");
    assert_eq!(
        trans, 2,
        "the sync gap lands before the blend: {:?}",
        overlay.segments
    );
    let after = &overlay.segments[trans + 1];
    assert!(
        matches!(after, Segment::Clip(c) if c.id == 7),
        "the blend still touches its incoming clip: {:?}",
        overlay.segments
    );
    assert_eq!(
        overlay.start_of(trans + 1),
        overlay.start_of(trans) + overlay.segments[trans].duration(),
        "no black gap between the blend and its clip: {:?}",
        overlay.segments
    );
    assert_ne!(overlay.segments, before, "the overlay took the sync gap");
}

/// F02.5: deleting the clip on the other side of a fade leaves a gap that
/// absorbs the fade's span, so only the clip's visible span disappears from
/// the base. The other tracks must not lose the gap-side blend span too.
#[test]
fn a_gap_side_fade_delete_removes_only_the_clip_span() {
    // Tail: [clip 0..5.6][fade 5.6..6][gap 6..8] — delete the clip.
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (asset, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    let clip = |id, ain, aout| {
        Segment::Clip(Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(ain),
            asset_out: Seconds::from_integer(aout),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    p.timeline.video_track_mut().unwrap().segments = vec![
        clip(1, 0, 6),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(2),
        }),
    ];
    let vi = p.timeline.add_track(TrackKind::Video);
    p.timeline.track_mut(vi).unwrap().segments = vec![clip(6, 0, 10)];
    let blend =
        edit::add_transition(&p, 0, 6.0, TransitionKind::FadeBlack, Seconds::new(12, 30)).unwrap();
    History::default().apply(&mut p, blend, 0).unwrap();
    assert_eq!(
        p.timeline.video_track().unwrap().end(),
        Seconds::from_integer(8)
    );

    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Delete {
            track: 0,
            target: Target::Clip(1),
            ripple: true,
        },
        0.0,
    )
    .unwrap();
    let base = &p.timeline.video_track().unwrap().segments;
    assert!(
        matches!(&base[..], [Segment::Gap(g)] if g.duration == Seconds::new(12, 5)),
        "the blend span folded into the surviving gap: {base:?}"
    );
    let overlay = &p.timeline.track(vi).unwrap().segments;
    assert!(
        matches!(&overlay[..], [Segment::Clip(c)]
            if c.asset_in == Seconds::new(28, 5)
                && c.duration() == Seconds::new(22, 5)),
        "the overlay lost [0, 5.6), not [0, 6): {overlay:?}"
    );

    // Head mirror: [gap 0..2][fade 2..2.4][clip 2.4..8] — delete the clip.
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (asset, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    let clip = |id, ain, aout| {
        Segment::Clip(Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(ain),
            asset_out: Seconds::from_integer(aout),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Gap(Gap {
            duration: Seconds::from_integer(2),
        }),
        clip(1, 0, 6),
    ];
    let vi = p.timeline.add_track(TrackKind::Video);
    p.timeline.track_mut(vi).unwrap().segments = vec![clip(6, 0, 10)];
    let blend =
        edit::add_transition(&p, 0, 2.0, TransitionKind::FadeBlack, Seconds::new(12, 30)).unwrap();
    History::default().apply(&mut p, blend, 0).unwrap();
    assert_eq!(
        p.timeline.video_track().unwrap().end(),
        Seconds::from_integer(8)
    );

    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Delete {
            track: 0,
            target: Target::Clip(1),
            ripple: true,
        },
        0.0,
    )
    .unwrap();
    let base = &p.timeline.video_track().unwrap().segments;
    assert!(
        matches!(&base[..], [Segment::Gap(g)] if g.duration == Seconds::new(12, 5)),
        "the blend span folded into the preceding gap: {base:?}"
    );
    let overlay = &p.timeline.track(vi).unwrap().segments;
    assert!(
        matches!(&overlay[..], [Segment::Clip(a), Segment::Clip(b)]
            if a.asset_out == Seconds::new(12, 5)
                && b.asset_in == Seconds::from_integer(8)
                && p.timeline.track(vi).unwrap().start_of(1) == Seconds::new(12, 5)),
        "the overlay lost [2.4, 8), not [2, 8): {overlay:?}"
    );
}

/// F02.6: a far-edge insert on a base blend with no preceding gap still
/// grows other tracks at the blend start, not the raw far edge.
#[test]
fn a_far_edge_insert_without_a_preceding_gap_grows_at_the_blend_start() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (asset, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    let clip = |id| {
        Segment::Clip(Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(5),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    p.timeline.video_track_mut().unwrap().segments = vec![clip(1), clip(2)];
    let blend = edit::add_transition(
        &p,
        0,
        5.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    History::default().apply(&mut p, blend, 0).unwrap();
    let vi = p.timeline.add_track(TrackKind::Video);
    p.timeline.track_mut(vi).unwrap().segments = vec![clip(6)];

    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::InsertGap {
            track: 0,
            at: 5.0,
            len: GapLen::Frames(30),
        },
        5.0,
    )
    .unwrap();

    let overlay = &p.timeline.track(vi).unwrap().segments;
    assert!(
        matches!(&overlay[..], [Segment::Clip(a), Segment::Gap(g), Segment::Clip(b)]
            if a.asset_out == Seconds::from_integer(4)
                && g.duration == Seconds::from_integer(1)
                && b.asset_in == Seconds::from_integer(4)),
        "the overlay gap lands at the blend start 4 s: {overlay:?}"
    );
    assert_eq!(
        p.timeline.track(vi).unwrap().start_of(1),
        Seconds::from_integer(4),
        "not the raw far edge at 5 s"
    );
}

// An edge fade belongs to the clip it fades: deleting that clip removes the
// clip plus fade span from the base, and the plan starts at the old head.
#[test]
fn an_edge_fade_delete_plans_the_whole_clip_span() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (asset, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    let clip = Segment::Clip(Clip {
        id: 1,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(6),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    });
    p.timeline.video_track_mut().unwrap().segments = vec![clip];
    let fade = edit::add_transition(&p, 0, 0.0, TransitionKind::FadeBlack, Seconds::new(12, 30))
        .expect("leading fade");
    History::default().apply(&mut p, fade, 0).unwrap();
    let index = p
        .timeline
        .video_track()
        .unwrap()
        .clip_or_text_index(1)
        .expect("clip");
    let batch = edit::delete_segment_on(&p, 0, index, true).expect("ripple delete");
    assert_eq!(
        batch.sync,
        SyncPlan::new(Seconds::from_integer(0), Seconds::from_integer(-6)),
        "the plan removes [0, 6) including the fade span"
    );
}

// A gap ending before a blend absorbs a far-edge insert at its own old end,
// not at the raw far edge.
#[test]
fn a_gap_before_a_blend_absorbs_a_far_edge_insert_at_its_end() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (asset, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    let clip = |id| {
        Segment::Clip(Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(4),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    p.timeline.video_track_mut().unwrap().segments = vec![
        clip(1),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(2),
        }),
        clip(2),
    ];
    let blend = edit::add_transition(&p, 0, 6.0, TransitionKind::FadeBlack, Seconds::new(12, 30))
        .expect("fade before the clip");
    History::default().apply(&mut p, blend, 0).unwrap();
    let batch = edit::insert_gap_on(&p, 0, 6.4, 30).expect("far-edge gap insert");
    assert_eq!(
        batch.sync,
        SyncPlan::new(Seconds::from_integer(6), Seconds::from_integer(1)),
        "the gap grows at its old end 6 s, before the 6.4 s blend far edge"
    );
}

#[test]
fn a_sync_gap_at_a_black_fade_far_edge_stays_after_the_fade() {
    use crate::timeline::{Transition, TransitionSource};
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("20"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
        1,
        a,
        Seconds::from_integer(0),
        Seconds::from_integer(6),
    ))];
    let vi = p.timeline.add_track(TrackKind::Video);
    p.timeline.track_mut(vi).unwrap().segments = vec![
        Segment::Clip(Clip::new(
            10,
            a,
            Seconds::from_integer(0),
            Seconds::from_integer(1),
        )),
        Segment::Transition(Transition {
            id: 11,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::FadeBlack,
            a: TransitionSource::Clip {
                asset: a,
                src_in: Seconds::from_integer(1),
                src_out: Seconds::from_integer(2),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Black,
        }),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
    ];
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::InsertGap {
            track: 0,
            at: 2.0,
            len: GapLen::Frames(30),
        },
        2.0,
    )
    .expect("insert gap on the base");
    let follower = &p.timeline.track(vi).unwrap().segments;
    assert!(
        matches!(&follower[..], [Segment::Clip(_), Segment::Transition(_), Segment::Gap(g)]
            if g.duration == Seconds::from_integer(2)),
        "the sync gap stays after the black-sided fade: {follower:?}"
    );
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
}
