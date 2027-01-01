//! Base-track sync for trims: the addressed head/tail/gap span follows.

use super::sync::sync_pair;
use super::*;
use crate::timeline::{Transition, TransitionSource};

fn total(track: &crate::timeline::Track) -> Seconds {
    track.end()
}

#[test]
fn a_ripple_trim_in_removes_the_head_from_every_track() {
    let (mut p, ai) = sync_pair();
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::TrimIn {
            track: 0,
            at: 1.0,
            ripple: true,
            target: None,
        },
        1.0,
    )
    .unwrap();
    assert_eq!(
        total(p.timeline.track(ai).unwrap()),
        Seconds::from_integer(3)
    );
    let base = &p.timeline.video_track().unwrap().segments;
    assert!(
        matches!(&base[0], Segment::Clip(c)
            if c.asset_in == Seconds::from_integer(1)
                && c.asset_out == Seconds::from_integer(2)),
        "{base:?}"
    );
    let audio = &p.timeline.track(ai).unwrap().segments;
    assert!(
        matches!(&audio[..], [Segment::Clip(c)]
            if c.asset_in == Seconds::from_integer(1)
                && c.asset_out == Seconds::from_integer(4)
                && c.duration() == Seconds::from_integer(3)),
        "the audio head is removed too, not its tail: {audio:?}"
    );
    assert_eq!(h.depth(), 1, "one undo entry for both tracks");

    run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    let audio = &p.timeline.track(ai).unwrap().segments;
    assert!(
        matches!(&audio[..], [Segment::Clip(c)]
            if c.asset_in == Seconds::from_integer(0)
                && c.asset_out == Seconds::from_integer(4)),
        "undo restores the audio head: {audio:?}"
    );
}

#[test]
fn a_ripple_trim_out_removes_the_tail_from_every_track() {
    let (mut p, ai) = sync_pair();
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::TrimOut {
            track: 0,
            at: 3.0,
            ripple: true,
            target: None,
        },
        3.0,
    )
    .unwrap();
    assert_eq!(
        total(p.timeline.track(ai).unwrap()),
        Seconds::from_integer(3)
    );
    let base = &p.timeline.video_track().unwrap().segments;
    assert!(
        matches!(&base[1], Segment::Clip(c)
            if c.asset_in == Seconds::from_integer(2)
                && c.asset_out == Seconds::from_integer(3)),
        "{base:?}"
    );
    let audio = &p.timeline.track(ai).unwrap().segments;
    assert!(
        matches!(&audio[..], [Segment::Clip(c)]
            if c.asset_in == Seconds::from_integer(0)
                && c.asset_out == Seconds::from_integer(3)
                && c.duration() == Seconds::from_integer(3)),
        "the audio tail is removed with the base tail: {audio:?}"
    );
    assert_eq!(h.depth(), 1, "one undo entry for both tracks");
}

#[test]
fn a_non_ripple_trim_plans_no_sync_ops() {
    for action in [
        Action::TrimIn {
            track: 0,
            at: 1.0,
            ripple: false,
            target: None,
        },
        Action::TrimOut {
            track: 0,
            at: 1.0,
            ripple: false,
            target: None,
        },
    ] {
        let (mut p, ai) = sync_pair();
        let audio_before = p.timeline.track(ai).unwrap().segments.clone();
        let mut h = History::default();
        let mut reg = None;
        run_action(&mut p, &mut h, &mut reg, &action, 1.0).expect("a gap-leaving trim");
        assert_eq!(
            p.timeline.track(ai).unwrap().segments,
            audio_before,
            "{action:?} changes no length, so no synced track moves"
        );
    }
}

#[test]
fn an_extend_head_trim_ripple_removes_the_head_from_every_track() {
    let (mut p, ai) = sync_pair();
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Extend {
            track: 0,
            target: Target::Clip(1),
            edge: Edge::In,
            to: 1.0,
            ripple: true,
        },
        0.0,
    )
    .expect("the extend head trim succeeds");
    let base = &p.timeline.video_track().unwrap().segments;
    assert!(
        matches!(&base[0], Segment::Clip(c)
            if c.asset_in == Seconds::from_integer(1)
                && c.asset_out == Seconds::from_integer(2)),
        "{base:?}"
    );
    let audio = &p.timeline.track(ai).unwrap().segments;
    assert!(
        matches!(&audio[..], [Segment::Clip(c)]
            if c.asset_in == Seconds::from_integer(1)
                && c.asset_out == Seconds::from_integer(4)
                && c.duration() == Seconds::from_integer(3)),
        "an extend-mode head trim removes the audio head too: {audio:?}"
    );
}

#[test]
fn a_gap_edge_consume_removes_the_region_from_every_track() {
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
            link: None,
        })
    };
    p.timeline.video_track_mut().unwrap().segments = vec![
        clip(1, 0, 2),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(2),
        }),
        clip(2, 0, 2),
    ];
    let vi = p.timeline.add_track(TrackKind::Video);
    p.timeline.track_mut(vi).unwrap().segments = vec![clip(6, 0, 6)];
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::TrimOut {
            track: 0,
            at: 2.0,
            ripple: true,
            target: None,
        },
        2.0,
    )
    .expect("the gap's outer edge consumes the region");
    assert_eq!(
        p.timeline.video_track().unwrap().end(),
        Seconds::from_integer(4)
    );
    let overlay = &p.timeline.track(vi).unwrap().segments;
    assert!(
        matches!(&overlay[..], [Segment::Clip(a), Segment::Clip(b)]
            if a.asset_out == Seconds::from_integer(2)
                && b.asset_in == Seconds::from_integer(4)
                && b.asset_out == Seconds::from_integer(6)
                && b.duration() == Seconds::from_integer(2)),
        "the overlay loses the [2,4) gap region: {overlay:?}"
    );
}

#[test]
fn a_trim_through_a_blend_edge_keeps_synced_tracks_aligned() {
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
            link: None,
        })
    };
    p.timeline.video_track_mut().unwrap().segments = vec![clip(1, 0, 3)];
    let batch = edit::add_transition_on(
        &p,
        0,
        0.0,
        TransitionKind::FadeBlack,
        Seconds::from_integer(1),
    )
    .expect("a leading fade");
    History::default().apply(&mut p, batch, 0).unwrap();
    let vi = p.timeline.add_track(TrackKind::Video);
    p.timeline.track_mut(vi).unwrap().segments = vec![clip(6, 0, 3)];

    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::TrimIn {
            track: 0,
            at: 0.5,
            ripple: true,
            target: None,
        },
        0.5,
    )
    .expect("the trim inside the fade edge succeeds");
    assert_eq!(p.timeline.video_track().unwrap().end(), Seconds::new(5, 2));
    let overlay = &p.timeline.track(vi).unwrap().segments;
    assert!(
        matches!(&overlay[..], [Segment::Clip(c)]
            if c.asset_in == Seconds::new(1, 2)
                && c.asset_out == Seconds::from_integer(3)
                && c.duration() == Seconds::new(5, 2)),
        "the overlay loses the trimmed head [0,0.5), not the suffix [0.5,1): {overlay:?}"
    );
}

#[test]
fn a_ripple_trim_on_a_leading_gap_removes_the_head_from_every_track() {
    let (mut p, ai) = sync_pair();
    // Base: [gap 0..2][clip 2..4]; audio: one clip 0..4.
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Gap(Gap {
            duration: Seconds::from_integer(2),
        }),
        Segment::Clip(Clip {
            id: 1,
            asset: 1,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(2),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
    ];
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::TrimIn {
            track: 0,
            at: 1.0,
            ripple: true,
            target: None,
        },
        1.0,
    )
    .unwrap();
    let base = &p.timeline.video_track().unwrap().segments;
    assert!(
        matches!(&base[..], [Segment::Gap(g), Segment::Clip(_)]
            if g.duration == Seconds::from_integer(1)),
        "{base:?}"
    );
    assert_eq!(
        total(p.timeline.track(ai).unwrap()),
        Seconds::from_integer(3)
    );
    let audio = &p.timeline.track(ai).unwrap().segments;
    assert!(
        matches!(&audio[..], [Segment::Clip(c)]
            if c.asset_in == Seconds::from_integer(1)
                && c.asset_out == Seconds::from_integer(4)
                && c.duration() == Seconds::from_integer(3)),
        "the gap trim removes the audio head, not a middle second: {audio:?}"
    );
}

#[test]
fn a_gap_edge_trim_beside_a_stale_blend_syncs_the_removed_span() {
    // Base: stale clip [0,2.5] · fade [2.5,3.5] (its src_in 2 no longer
    // matches the clip's asset_out 2.5, so deleting the fade does not restore
    // a handle) · gap [3.5,4.5]. Consuming the gap at 3.5 swallows the fade
    // too, shrinking the base by 2 s.
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (asset, _) = p
        .add_asset("/media/v1.mp4".into(), probe_report("10"))
        .expect("asset");
    let clip = |id, ain: Seconds, aout: Seconds| {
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
    let fade = Transition {
        id: 3,
        dur: Seconds::from_integer(1),
        kind: TransitionKind::FadeBlack,
        a: TransitionSource::Clip {
            asset,
            src_in: Seconds::from_integer(2),
            src_out: Seconds::from_integer(3),
            effects: Vec::new(),
            owner: None,
        },
        b: TransitionSource::Black,
    };
    p.timeline.video_track_mut().unwrap().segments = vec![
        clip(1, Seconds::from_integer(0), Seconds::new(5, 2)),
        Segment::Transition(fade),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
    ];
    let vi = p.timeline.add_track(TrackKind::Video);
    p.timeline.track_mut(vi).unwrap().segments =
        vec![clip(6, Seconds::from_integer(0), Seconds::new(9, 2))];

    let mut h = History::default();
    let mut reg = None;
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::TrimOut {
            track: 0,
            at: 3.5,
            ripple: true,
            target: None,
        },
        3.5,
    )
    .expect("the gap edge consumes the region");
    assert!(!out.desc.contains("sync skipped"), "{}", out.desc);
    assert_eq!(p.timeline.video_track().unwrap().end(), Seconds::new(5, 2));
    let overlay = &p.timeline.track(vi).unwrap().segments;
    assert!(
        matches!(&overlay[..], [Segment::Clip(c)]
            if c.asset_in == Seconds::from_integer(0)
                && c.asset_out == Seconds::new(5, 2)
                && c.duration() == Seconds::new(5, 2)),
        "the overlay loses the whole [2.5,4.5), not just the gap: {overlay:?}"
    );
    assert_eq!(
        p.timeline.track(vi).unwrap().end(),
        Seconds::new(5, 2),
        "both tracks end together"
    );
}

#[test]
fn a_ripple_trim_beside_a_blend_syncs_the_trimmed_span() {
    // Base after the dissolve: C1 [0,2) · blend [2,3) · C2 [3,5).
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (asset, _) = p
        .add_asset("/media/v1.mp4".into(), probe_report("10"))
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
    p.timeline.video_track_mut().unwrap().segments = vec![clip(1, 0, 3), clip(2, 0, 3)];
    let batch = edit::add_transition_on(
        &p,
        0,
        3.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .expect("a 1 s dissolve");
    History::default().apply(&mut p, batch, 0).unwrap();
    // Overlay spans the whole old timeline.
    let vi = p.timeline.add_track(TrackKind::Video);
    p.timeline.track_mut(vi).unwrap().segments = vec![clip(6, 0, 5)];

    let mut h = History::default();
    let mut reg = None;
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::TrimOut {
            track: 0,
            at: 1.0,
            ripple: true,
            target: None,
        },
        1.0,
    )
    .expect("the ripple trim succeeds");
    assert!(!out.desc.contains("sync skipped"), "{}", out.desc);
    let overlay = &p.timeline.track(vi).unwrap().segments;
    assert!(
        matches!(&overlay[..], [Segment::Clip(a), Segment::Clip(b)]
            if a.asset_in == Seconds::from_integer(0)
                && a.asset_out == Seconds::from_integer(1)
                && b.asset_in == Seconds::from_integer(2)
                && b.asset_out == Seconds::from_integer(5)
                && b.duration() == Seconds::from_integer(3)),
        "the overlay loses the trimmed [1,2), not the blend's old [2,3): {overlay:?}"
    );
    assert_eq!(
        p.timeline.track(vi).unwrap().end(),
        Seconds::from_integer(4)
    );
}

#[test]
fn an_extend_gap_head_inward_trim_removes_the_head_from_every_track() {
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
    p.timeline.video_track_mut().unwrap().segments = vec![
        clip(1, 0, 2),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(2),
        }),
        clip(2, 0, 2),
    ];
    let ai = p.timeline.add_track(TrackKind::Audio);
    p.timeline.track_mut(ai).unwrap().segments = vec![clip(9, 0, 6)];

    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Extend {
            track: 0,
            target: Target::Segment(1),
            edge: Edge::In,
            to: 3.0,
            ripple: false,
        },
        3.0,
    )
    .expect("the inward gap-head trim succeeds");
    assert_eq!(
        p.timeline.video_track().unwrap().end(),
        Seconds::from_integer(5)
    );
    let audio = &p.timeline.track(ai).unwrap().segments;
    assert!(
        matches!(
            &audio[..],
            [Segment::Clip(a), Segment::Clip(b)]
                if a.asset_in == Seconds::from_integer(0)
                    && a.asset_out == Seconds::from_integer(2)
                    && b.asset_in == Seconds::from_integer(3)
                    && b.asset_out == Seconds::from_integer(6)
        ),
        "the follower loses the gap head [2, 3), not its tail: {audio:?}"
    );
    assert_eq!(h.depth(), 1, "one undo entry for base and follower");
    run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    let audio = &p.timeline.track(ai).unwrap().segments;
    assert!(
        matches!(&audio[..], [Segment::Clip(c)]
            if c.asset_in == Seconds::from_integer(0)
                && c.asset_out == Seconds::from_integer(6)),
        "undo restores the whole follower clip: {audio:?}"
    );
}
