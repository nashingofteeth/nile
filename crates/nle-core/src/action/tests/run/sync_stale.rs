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
    let blend = edit::add_transition(&p, 0, 12.0, TransitionKind::Dissolve, Seconds::new(12, 30))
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
    let t1 = edit::add_transition(&p, 0, 6.0, TransitionKind::Dissolve, Seconds::new(12, 30))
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
    let t2 = edit::add_transition(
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
