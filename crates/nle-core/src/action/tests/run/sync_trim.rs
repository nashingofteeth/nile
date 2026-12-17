//! Base-track sync for trims: the addressed head/tail/gap span follows.

use super::sync::sync_pair;
use super::*;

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
