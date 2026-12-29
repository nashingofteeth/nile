//! Speed changes on an unlinked clip beside a transition that touches a linked
//! peer: linked audio compensation stays in step without widening the ordinary
//! unlinked speed path.

use super::*;
use crate::timeline::Transition;

fn clip(id: u32, asset: u32, start: i64, end: i64) -> Segment {
    Segment::Clip(Clip {
        id,
        asset,
        asset_in: Seconds::from_integer(start),
        asset_out: Seconds::from_integer(end),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })
}

fn gap(secs: i64) -> Segment {
    Segment::Gap(crate::timeline::Gap {
        duration: Seconds::from_integer(secs),
    })
}

fn transition(p: &Project, track: usize) -> Transition {
    p.timeline.tracks[track]
        .segments
        .iter()
        .find_map(|seg| match seg {
            Segment::Transition(t) => Some(t.clone()),
            _ => None,
        })
        .expect("transition")
}

fn clips(p: &Project, track: usize) -> Vec<Clip> {
    p.timeline.tracks[track]
        .segments
        .iter()
        .filter_map(|seg| match seg {
            Segment::Clip(c) => Some(c.clone()),
            _ => None,
        })
        .collect()
}

fn speed(clip_id: u32, rate: Seconds) -> Action {
    Action::SetSpeed {
        track: 0,
        clip: clip_id,
        rate,
    }
}

/// Clip-left seam: unlinked left clip1 + linked right cut (video clip2 +
/// audio clip4) with an existing 3 s audio gap covering a 2 s blend.
fn unlinked_left_beside_right_link() -> (Project, Option<Register>, History) {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let asset = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset")
        .0;
    p.timeline.add_track(TrackKind::Audio);
    p.timeline.tracks[0].segments = vec![clip(1, asset, 0, 4), clip(2, asset, 0, 4)];
    p.timeline.tracks[1].segments = vec![clip(3, asset, 0, 1), gap(3), clip(4, asset, 0, 4)];
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Link { clips: vec![2, 4] },
        0.0,
    )
    .unwrap();
    let add = Action::Transition {
        track: 0,
        at: 4.0,
        kind: Some(TransitionKind::Dissolve),
        len: Some(TransitionLen::Frames(60)),
    };
    run_action(&mut p, &mut h, &mut reg, &add, 4.0).unwrap();
    (p, reg, h)
}

/// Clip-left seam: linked left cut (video clip1 + audio clip3) + unlinked
/// right video clip2 (no right audio member).
fn unlinked_right_beside_left_link() -> (Project, Option<Register>, History) {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let asset = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset")
        .0;
    p.timeline.add_track(TrackKind::Audio);
    p.timeline.tracks[0].segments = vec![clip(1, asset, 0, 4), clip(2, asset, 0, 4)];
    p.timeline.tracks[1].segments = vec![clip(3, asset, 0, 4)];
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Link { clips: vec![1, 3] },
        0.0,
    )
    .unwrap();
    let add = Action::Transition {
        track: 0,
        at: 4.0,
        kind: Some(TransitionKind::Dissolve),
        len: Some(TransitionLen::Frames(60)),
    };
    run_action(&mut p, &mut h, &mut reg, &add, 4.0).unwrap();
    (p, reg, h)
}

#[test]
fn unlinked_left_speed_reconciles_right_linked_transition_audio() {
    let (mut p, reg, mut h) = unlinked_left_beside_right_link();
    let mut reg = reg;
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let before = p.clone();
    let depth = h.depth();

    let noop = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &speed(1, Seconds::from_integer(1)),
        0.0,
    )
    .unwrap();
    assert!(!noop.changed, "{noop:?}");
    assert_eq!(h.depth(), depth);
    assert_eq!(p.timeline.tracks, before.timeline.tracks);

    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &speed(1, Seconds::from_integer(2)),
        0.0,
    )
    .unwrap();
    assert!(out.changed, "{out:?}");
    assert!(out.desc.contains("linked transition"), "{}", out.desc);
    assert_eq!(h.depth(), depth + 1, "one undo entry");
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let frame = Seconds::new(1, 30);
    assert_eq!(transition(&p, 0).dur, frame);
    let video = clips(&p, 0);
    let audio = clips(&p, 1);
    assert_eq!(video[0].speed, Seconds::from_integer(2));
    assert_eq!(video[0].asset_out, Seconds::new(59, 15));
    assert_eq!(video[1].asset_in, frame);
    assert_eq!(
        audio[1].asset_in, frame,
        "linked right audio head follows video"
    );
    assert_eq!(audio[1].speed, Seconds::from_integer(1));
    let Segment::Gap(g) = &p.timeline.tracks[1].segments[1] else {
        panic!("audio gap: {:?}", p.timeline.tracks[1]);
    };
    assert_eq!(g.duration, Seconds::from_integer(1));
    assert_eq!(p.timeline.tracks[0].start_of(2), Seconds::from_integer(2));
    assert_eq!(p.timeline.tracks[1].start_of(2), Seconds::from_integer(2));
    assert_eq!(p.timeline.tracks[0].end(), Seconds::new(179, 30));
    assert_eq!(p.timeline.tracks[1].end(), Seconds::new(179, 30));

    run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    assert_eq!(p.timeline.tracks, before.timeline.tracks);
    assert_eq!(h.depth(), depth);
}

#[test]
fn unlinked_right_speed_reconciles_left_linked_transition_audio() {
    let (mut p, reg, mut h) = unlinked_right_beside_left_link();
    let mut reg = reg;
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let before = p.clone();
    let depth = h.depth();
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &speed(2, Seconds::from_integer(2)),
        0.0,
    )
    .unwrap();
    assert!(out.changed, "{out:?}");
    assert_eq!(h.depth(), depth + 1);
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let frame = Seconds::new(1, 30);
    assert_eq!(transition(&p, 0).dur, frame);
    let video = clips(&p, 0);
    let audio = clips(&p, 1);
    assert_eq!(video[0].asset_out, Seconds::new(119, 30));
    assert_eq!(
        audio[0].asset_out, video[0].asset_out,
        "linked left audio follows video"
    );
    let Segment::Gap(g) = &p.timeline.tracks[1].segments[1] else {
        panic!("audio gap: {:?}", p.timeline.tracks[1]);
    };
    assert_eq!(g.duration, frame, "gap tracks the new blend");
    assert_eq!(p.timeline.tracks[0].start_of(2), Seconds::from_integer(4));
    assert_eq!(p.timeline.tracks[1].end(), Seconds::from_integer(4));
    assert_eq!(video[1].speed, Seconds::from_integer(2));
    assert_eq!(video[1].asset_in, Seconds::new(1, 15));
    assert_eq!(p.timeline.tracks[0].end(), Seconds::new(179, 30));
    run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    assert_eq!(p.timeline.tracks, before.timeline.tracks);
    assert_eq!(h.depth(), depth);
}

#[test]
fn unlinked_speed_refuses_mismatched_linked_audio_layout() {
    let (mut p, reg, mut h) = unlinked_left_beside_right_link();
    let mut reg = reg;
    let Segment::Gap(g) = &mut p.timeline.tracks[1].segments[1] else {
        panic!("audio gap");
    };
    g.duration = Seconds::from_integer(1);
    let before = p.clone();
    let depth = h.depth();
    let err = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &speed(1, Seconds::from_integer(2)),
        0.0,
    )
    .unwrap_err();
    assert!(matches!(err, EditError::LinkGroup(_, _)), "{err}");
    assert_eq!(p.timeline.tracks, before.timeline.tracks);
    assert_eq!(h.depth(), depth);
}

#[test]
fn unlinked_speed_refuses_missing_linked_peer_transition() {
    // Left link spans two video tracks + audio; right side is one unlinked
    // video clip. Removing the peer transition on the second video track must
    // refuse speed on the unlinked right clip before applying.
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let asset = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset")
        .0;
    p.timeline.add_track(TrackKind::Video);
    p.timeline.add_track(TrackKind::Audio);
    p.timeline.tracks[0].segments = vec![clip(1, asset, 0, 4), clip(2, asset, 0, 4)];
    p.timeline.tracks[1].segments = vec![clip(3, asset, 0, 4)];
    p.timeline.tracks[2].segments = vec![clip(4, asset, 0, 4)];
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Link {
            clips: vec![1, 3, 4],
        },
        0.0,
    )
    .unwrap();
    let add = Action::Transition {
        track: 0,
        at: 4.0,
        kind: Some(TransitionKind::Dissolve),
        len: Some(TransitionLen::Frames(60)),
    };
    run_action(&mut p, &mut h, &mut reg, &add, 4.0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    p.timeline.tracks[1]
        .segments
        .retain(|seg| !matches!(seg, Segment::Transition(_)));
    let before = p.clone();
    let depth = h.depth();
    let err = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &speed(2, Seconds::from_integer(2)),
        0.0,
    )
    .unwrap_err();
    assert!(matches!(err, EditError::LinkGroup(_, _)), "{err}");
    assert_eq!(p.timeline.tracks, before.timeline.tracks);
    assert_eq!(h.depth(), depth);
}

#[test]
fn unlinked_right_speed_reconciles_multicam_left_linked_transition() {
    // Multi-cam left link spans two video tracks + audio; the right side is one
    // unlinked video clip. Speeding it retimes the peer video transition and
    // reconciles linked video handles, audio tail and gap on the clone.
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let asset = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset")
        .0;
    p.timeline.add_track(TrackKind::Video);
    p.timeline.add_track(TrackKind::Audio);
    p.timeline.tracks[0].segments = vec![clip(1, asset, 0, 4), clip(2, asset, 0, 4)];
    p.timeline.tracks[1].segments = vec![clip(3, asset, 0, 4)];
    p.timeline.tracks[2].segments = vec![clip(4, asset, 0, 4)];
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Link {
            clips: vec![1, 3, 4],
        },
        0.0,
    )
    .unwrap();
    let add = Action::Transition {
        track: 0,
        at: 4.0,
        kind: Some(TransitionKind::Dissolve),
        len: Some(TransitionLen::Frames(60)),
    };
    run_action(&mut p, &mut h, &mut reg, &add, 4.0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let before = p.clone();
    let depth = h.depth();

    let noop = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &speed(2, Seconds::from_integer(1)),
        0.0,
    )
    .unwrap();
    assert!(!noop.changed, "{noop:?}");
    assert_eq!(h.depth(), depth);
    assert_eq!(p.timeline.tracks, before.timeline.tracks);

    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &speed(2, Seconds::from_integer(2)),
        0.0,
    )
    .unwrap();
    assert!(out.changed, "{out:?}");
    assert_eq!(h.depth(), depth + 1);
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let frame = Seconds::new(1, 30);
    let new_start = Seconds::new(119, 30);
    for track in 0..2 {
        assert_eq!(transition(&p, track).dur, frame, "track {track}");
        assert_eq!(
            p.timeline.tracks[track].start_of(1),
            new_start,
            "track {track}"
        );
        let c = &clips(&p, track)[0];
        assert_eq!(c.asset_out, new_start, "linked left video track {track}");
    }
    let video = clips(&p, 0);
    assert_eq!(video[1].speed, Seconds::from_integer(2));
    assert_eq!(video[1].asset_in, Seconds::new(1, 15));
    assert_eq!(p.timeline.tracks[0].start_of(2), Seconds::from_integer(4));
    assert_eq!(p.timeline.tracks[0].end(), Seconds::new(179, 30));
    let audio = clips(&p, 2);
    assert_eq!(audio[0].asset_out, new_start);
    let Segment::Gap(g) = &p.timeline.tracks[2].segments[1] else {
        panic!("audio gap: {:?}", p.timeline.tracks[2]);
    };
    assert_eq!(g.duration, frame);
    assert_eq!(p.timeline.tracks[2].end(), Seconds::from_integer(4));

    run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    assert_eq!(p.timeline.tracks, before.timeline.tracks);
    assert_eq!(h.depth(), depth);
}
