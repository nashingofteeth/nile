//! Sync planning for stale-handle leave-gap deletes.

use super::*;

// A leave-gap delete can still shorten the base when an adjacent blend has a
// stale handle and cannot restore the surviving neighbour: the transition
// span disappears, so followers must lose that span too.
#[test]
fn a_stale_handle_leave_gap_delete_ripples_the_follower() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/a.mp4".into(), probe_report("20"))
        .expect("asset a");
    let (b, _) = p
        .add_asset("/media/b.mp4".into(), probe_report("20"))
        .expect("asset b");
    let (c, _) = p
        .add_asset("/media/c.mp4".into(), probe_report("20"))
        .expect("asset c");
    let clip = |id, asset, ain, aout| {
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
    p.timeline.video_track_mut().unwrap().segments =
        vec![clip(1, a, 0, 6), clip(2, b, 0, 6), clip(3, c, 0, 5)];
    let blend =
        edit::add_transition_on(&p, 0, 12.0, TransitionKind::Dissolve, Seconds::new(12, 30))
            .expect("B/C dissolve");
    History::default().apply(&mut p, blend, 0).unwrap();
    // Make C's head stale relative to the blend's borrowed handle while keeping
    // its visible duration, so deleting B must drop the transition span.
    if let Some(Segment::Clip(right)) = p
        .timeline
        .video_track_mut()
        .unwrap()
        .segments
        .iter_mut()
        .find(|s| matches!(s, Segment::Clip(c) if c.id == 3))
    {
        right.asset_in += Seconds::from_integer(1);
        right.asset_out += Seconds::from_integer(1);
    }
    let ai = p.timeline.add_track(TrackKind::Audio);
    p.timeline.track_mut(ai).unwrap().segments = vec![clip(7, a, 0, 20)];

    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Delete {
            track: 0,
            target: Target::Clip(2),
            ripple: false,
        },
        0.0,
    )
    .expect("leave-gap delete");
    assert_eq!(
        p.timeline.video_track().unwrap().end(),
        Seconds::new(81, 5),
        "the stale blend span disappears"
    );
    let follower = p.timeline.track(ai).unwrap();
    assert_eq!(
        follower.end(),
        Seconds::new(98, 5),
        "the synced follower loses the same 0.4 s transition span"
    );
    assert_eq!(
        follower.segments.len(),
        2,
        "the removed [11.6, 12) span splits the follower: {:?}",
        follower.segments
    );
    assert_eq!(h.depth(), 1, "one undo entry for base and follower");
}

// Between two transitions, a stale left clip lets the left blend span
// disappear while the restored right neighbour absorbs the right blend:
// the base shrinks at the left span, and followers must lose that span.
#[test]
fn a_stale_left_restored_right_leave_gap_delete_removes_the_stale_transition_span() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/a.mp4".into(), probe_report("20"))
        .expect("asset a");
    let (b, _) = p
        .add_asset("/media/b.mp4".into(), probe_report("20"))
        .expect("asset b");
    let (c, _) = p
        .add_asset("/media/c.mp4".into(), probe_report("20"))
        .expect("asset c");
    let clip = |id, asset, ain, aout| {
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
    p.timeline.video_track_mut().unwrap().segments =
        vec![clip(1, a, 0, 6), clip(2, b, 0, 6), clip(3, c, 0, 5)];
    let t1 = edit::add_transition_on(&p, 0, 6.0, TransitionKind::Dissolve, Seconds::new(12, 30))
        .expect("A/B dissolve");
    History::default().apply(&mut p, t1, 0).unwrap();
    let cut = {
        let tr = p.timeline.video_track().unwrap();
        let ci = tr
            .segments
            .iter()
            .position(|s| matches!(s, Segment::Clip(c) if c.id == 3))
            .unwrap();
        tr.start_of(ci)
    };
    let t2 = edit::add_transition_on(
        &p,
        0,
        crate::time::secs_f64(&cut),
        TransitionKind::Dissolve,
        Seconds::new(12, 30),
    )
    .expect("B/C dissolve");
    History::default().apply(&mut p, t2, 0).unwrap();
    if let Some(Segment::Clip(left)) = p
        .timeline
        .video_track_mut()
        .unwrap()
        .segments
        .iter_mut()
        .find(|s| matches!(s, Segment::Clip(c) if c.id == 1))
    {
        left.asset_out -= Seconds::new(1, 30);
    }
    let ai = p.timeline.add_track(TrackKind::Audio);
    p.timeline.track_mut(ai).unwrap().segments = vec![clip(9, a, 0, 20)];

    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Delete {
            track: 0,
            target: Target::Clip(2),
            ripple: false,
        },
        0.0,
    )
    .expect("leave-gap delete");
    assert_eq!(
        p.timeline.video_track().unwrap().end(),
        Seconds::new(473, 30),
        "the stale left blend span disappears from the base"
    );
    let follower = p.timeline.track(ai).unwrap();
    assert_eq!(
        follower.end(),
        Seconds::from_integer(20) - Seconds::new(12, 30),
        "the follower loses the same 0.4 s span"
    );
    assert_eq!(
        follower.segments.len(),
        2,
        "the follower splits at the stale transition: {:?}",
        follower.segments
    );
    assert!(
        matches!(
            &follower.segments[..],
            [Segment::Clip(first), Segment::Clip(second)]
                if first.asset_out == Seconds::new(167, 30)
                    && second.asset_in == Seconds::new(179, 30)
        ),
        "the removed span is the left transition [167/30, 179/30), not the right: {:?}",
        follower.segments
    );
}

#[test]
fn a_sync_removal_ending_at_a_follower_transition_start_skips_with_a_notice() {
    use crate::timeline::{TransitionKind, TransitionSource};
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/a.mp4".into(), probe_report("20"))
        .expect("asset a");
    let clip = |id, ain, aout| {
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
    p.timeline.video_track_mut().unwrap().segments =
        vec![clip(1, 0, 1), clip(2, 1, 2), clip(3, 2, 3)];
    let vi = p.timeline.add_track(TrackKind::Video);
    p.timeline.track_mut(vi).unwrap().segments = vec![
        clip(10, 0, 2),
        Segment::Transition(crate::timeline::Transition {
            id: 12,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Clip {
                asset: a,
                src_in: Seconds::from_integer(2),
                src_out: Seconds::from_integer(3),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Clip {
                asset: a,
                src_in: Seconds::from_integer(0),
                src_out: Seconds::from_integer(1),
                effects: Vec::new(),
                owner: None,
            },
        }),
        clip(11, 1, 2),
    ];
    let before = p.timeline.track(vi).unwrap().segments.clone();
    let mut h = History::default();
    let mut reg = None;
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Delete {
            track: 0,
            target: Target::Clip(2),
            ripple: true,
        },
        0.0,
    )
    .unwrap();
    assert!(out.desc.contains("sync skipped"), "{}", out.desc);
    assert_eq!(
        p.timeline.track(vi).unwrap().segments,
        before,
        "the follower track stays local with its transition intact"
    );
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
}

#[test]
fn a_sync_removal_at_a_black_fade_edge_shortens_the_gap() {
    use crate::timeline::{TransitionKind, TransitionSource};
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/a.mp4".into(), probe_report("20"))
        .expect("asset a");
    let vi = p.timeline.add_track(TrackKind::Video);
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
        1,
        a,
        Seconds::from_integer(0),
        Seconds::from_integer(4),
    ))];
    p.timeline.track_mut(vi).unwrap().segments = vec![
        Segment::Clip(Clip::new(
            10,
            a,
            Seconds::from_integer(0),
            Seconds::from_integer(1),
        )),
        Segment::Transition(crate::timeline::Transition {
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
    let mut next = None;
    let batch = edit::remove_span_on(
        &p,
        vi,
        Seconds::from_integer(2),
        Seconds::new(5, 2),
        &mut next,
    )
    .expect("removing part of the gap after a black-sided fade survives");
    let mut h = History::default();
    h.apply(&mut p, batch, 0).unwrap();
    let follower = &p.timeline.track(vi).unwrap().segments;
    assert!(
        matches!(&follower[..], [Segment::Clip(_), Segment::Transition(_), Segment::Gap(g)]
            if g.duration == Seconds::new(1, 2)),
        "the fade stays and the gap shortens: {follower:?}"
    );
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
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

#[test]
fn a_sync_removal_leaving_a_leading_black_fade_skips_with_a_notice() {
    use crate::timeline::{TransitionKind, TransitionSource};
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/a.mp4".into(), probe_report("20"))
        .expect("asset a");
    let clip = |id, ain, aout| {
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
    p.timeline.video_track_mut().unwrap().segments = vec![clip(1, 0, 1), clip(2, 1, 4)];
    let vi = p.timeline.add_track(TrackKind::Video);
    p.timeline.track_mut(vi).unwrap().segments = vec![
        Segment::Transition(crate::timeline::Transition {
            id: 12,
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
        clip(11, 1, 4),
    ];
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let before = p.timeline.track(vi).unwrap().segments.clone();
    let mut h = History::default();
    let mut reg = None;
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Delete {
            track: 0,
            target: Target::Clip(2),
            ripple: true,
        },
        0.0,
    )
    .unwrap();
    assert!(out.desc.contains("sync skipped"), "{}", out.desc);
    assert_eq!(
        p.timeline.track(vi).unwrap().segments,
        before,
        "the follower keeps its leading black fade and clip"
    );
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
}

#[test]
fn a_sync_removal_leaving_a_trailing_black_fade_applies() {
    use crate::timeline::{TransitionKind, TransitionSource};
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/a.mp4".into(), probe_report("20"))
        .expect("asset a");
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
        1,
        a,
        Seconds::from_integer(0),
        Seconds::from_integer(4),
    ))];
    let vi = p.timeline.add_track(TrackKind::Video);
    p.timeline.track_mut(vi).unwrap().segments = vec![
        Segment::Clip(Clip::new(
            10,
            a,
            Seconds::from_integer(0),
            Seconds::from_integer(5),
        )),
        Segment::Transition(crate::timeline::Transition {
            id: 11,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::FadeBlack,
            a: TransitionSource::Clip {
                asset: a,
                src_in: Seconds::from_integer(5),
                src_out: Seconds::from_integer(6),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Black,
        }),
    ];
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let mut next = Some(20);
    let batch = edit::remove_span_on(
        &p,
        vi,
        Seconds::from_integer(0),
        Seconds::from_integer(1),
        &mut next,
    )
    .expect("removing the clip head leaves the trailing black fade valid");
    let mut h = History::default();
    h.apply(&mut p, batch, 0).unwrap();
    let follower = &p.timeline.track(vi).unwrap().segments;
    assert!(
        matches!(&follower[..], [Segment::Clip(c), Segment::Transition(t)]
        if c.asset_in == Seconds::from_integer(1)
            && c.asset_out == Seconds::from_integer(5)
            && t.a == TransitionSource::Clip {
                asset: a,
                src_in: Seconds::from_integer(5),
                src_out: Seconds::from_integer(6),
                effects: Vec::new(),
                owner: None,
            }),
        "the shortened clip and trailing black fade survive: {follower:?}"
    );
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
}
