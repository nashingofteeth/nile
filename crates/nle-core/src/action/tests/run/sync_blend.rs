//! Master-track sync across blends: the addressed span and far-edge inserts.

use super::*;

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
