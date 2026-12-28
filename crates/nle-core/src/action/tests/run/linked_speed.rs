//! Linked speed changes beside transition audio compensation gaps.

use super::linked_transition::{linked_add, setup, transition};
use super::*;

fn clip_segments(p: &Project, track: usize) -> Vec<Clip> {
    p.timeline.tracks[track]
        .segments
        .iter()
        .filter_map(|seg| match seg {
            Segment::Clip(c) => Some(c.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn linked_speed_reconciles_transition_gap_and_neighbour_audio() {
    let (mut p, reg, mut h) = setup();
    let mut reg = reg;
    let long = Action::Transition {
        track: 0,
        at: 4.0,
        kind: Some(TransitionKind::Dissolve),
        len: Some(TransitionLen::Frames(90)),
    };
    run_action(&mut p, &mut h, &mut reg, &long, 4.0).unwrap();
    let before = p.clone();
    let depth = h.depth();
    let speed = Action::SetSpeed {
        track: 0,
        clip: 1,
        rate: Seconds::from_integer(2),
    };
    let out = run_action(&mut p, &mut h, &mut reg, &speed, 0.0).unwrap();
    assert!(out.changed, "{out:?}");
    assert_eq!(h.depth(), depth + 1, "one undo entry");
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());

    let video = transition(&p, 0);
    let video_peer = transition(&p, 1);
    assert_eq!(video.dur, video_peer.dur, "video peers stay equal");
    let audio = &p.timeline.tracks[2].segments;
    let Segment::Gap(gap) = &audio[1] else {
        panic!("audio gap: {audio:?}");
    };
    assert_eq!(gap.duration, video.dur, "gap matches retimed blend");
    assert_eq!(
        clip_segments(&p, 0)[0].asset_out,
        clip_segments(&p, 2)[0].asset_out,
        "left audio tail follows video"
    );
    assert_eq!(
        clip_segments(&p, 0)[1].asset_in,
        clip_segments(&p, 2)[1].asset_in,
        "right audio reclaimed head follows video"
    );
    assert_eq!(
        clip_segments(&p, 0)[0].speed,
        clip_segments(&p, 2)[0].speed,
        "linked speed matches on audio"
    );
    let second_start = |p: &Project, track: usize| p.timeline.tracks[track].start_of(2);
    assert_eq!(second_start(&p, 0), second_start(&p, 1));
    assert_eq!(second_start(&p, 0), second_start(&p, 2));
    let ends: Vec<Seconds> = (0..3).map(|t| p.timeline.tracks[t].end()).collect();
    assert_eq!(ends[0], ends[1]);
    assert_eq!(ends[0], ends[2], "all linked tracks keep the same end");

    run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    assert_eq!(p.timeline.tracks, before.timeline.tracks);
    assert_eq!(h.depth(), depth);
}

#[test]
fn linked_speed_refuses_missing_audio_gap_before_editing() {
    let (mut p, reg, mut h) = setup();
    let mut reg = reg;
    let add = linked_add();
    run_action(&mut p, &mut h, &mut reg, &add, 4.0).unwrap();
    p.timeline.tracks[2]
        .segments
        .retain(|seg| !matches!(seg, Segment::Gap(_)));
    let before = p.clone();
    let depth = h.depth();
    let speed = Action::SetSpeed {
        track: 0,
        clip: 1,
        rate: Seconds::from_integer(2),
    };
    let err = run_action(&mut p, &mut h, &mut reg, &speed, 0.0).unwrap_err();
    assert!(matches!(err, EditError::LinkGroup(_, _)), "{err}");
    assert_eq!(p.timeline.tracks, before.timeline.tracks);
    assert_eq!(h.depth(), depth);
}

fn set_speed_action(clip: u32, rate: Seconds) -> Action {
    Action::SetSpeed {
        track: 0,
        clip,
        rate,
    }
}

fn assert_audio_matches_video(p: &Project, gap: Seconds) {
    let video_a = clip_segments(p, 0);
    let video_b = transition(p, 0);
    assert_eq!(video_b.dur, transition(p, 1).dur, "video peers stay equal");
    assert_eq!(video_b.dur, gap, "audio gap follows retimed blend");
    assert_eq!(video_a[0].asset_out, clip_segments(p, 2)[0].asset_out);
    assert_eq!(video_a[1].asset_in, clip_segments(p, 2)[1].asset_in);
    for track in 0..3 {
        let second = p.timeline.tracks[track].start_of(2);
        assert_eq!(second, p.timeline.tracks[0].start_of(2), "track {track}");
        assert_eq!(p.timeline.tracks[track].end(), p.timeline.tracks[0].end());
    }
}

#[test]
fn linked_speed_reconciles_slowdown_and_right_side_transition_gap() {
    // Slow the left member down beside a long blend: the blend keeps its
    // span while the clip and audio tail stretch, and both sides stay aligned.
    let (mut p, reg, mut h) = setup();
    let mut reg = reg;
    let long = Action::Transition {
        track: 0,
        at: 4.0,
        kind: Some(TransitionKind::Dissolve),
        len: Some(TransitionLen::Frames(90)),
    };
    run_action(&mut p, &mut h, &mut reg, &long, 4.0).unwrap();
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &set_speed_action(1, Seconds::new(1, 2)),
        0.0,
    )
    .unwrap();
    assert!(out.changed, "{out:?}");
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    assert_audio_matches_video(&p, Seconds::from_integer(3));
    assert_eq!(clip_segments(&p, 0)[0].speed, Seconds::new(1, 2));
    assert_eq!(clip_segments(&p, 0)[0].speed, clip_segments(&p, 2)[0].speed);

    // Speed the right member up beside a long blend: the blend shrinks to one
    // frame and the unlinked neighbour video AND audio clip reclaim their head.
    let (mut p, reg, mut h) = setup();
    let mut reg = reg;
    run_action(&mut p, &mut h, &mut reg, &long, 4.0).unwrap();
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &set_speed_action(2, Seconds::from_integer(2)),
        0.0,
    )
    .unwrap();
    assert!(out.changed, "{out:?}");
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let frame = Seconds::new(1, 30);
    assert_audio_matches_video(&p, frame);
    assert_eq!(transition(&p, 0).dur, frame, "blend shrinks to one frame");
    let reclaimed = Seconds::new(119, 30);
    assert_eq!(clip_segments(&p, 0)[0].asset_out, reclaimed);
    assert_eq!(clip_segments(&p, 2)[0].asset_out, reclaimed);
    assert_eq!(clip_segments(&p, 0)[1].speed, Seconds::from_integer(2));
    assert_eq!(clip_segments(&p, 0)[1].speed, clip_segments(&p, 2)[1].speed);
    assert_eq!(clip_segments(&p, 0)[1].asset_in, Seconds::new(1, 15));
    assert_eq!(clip_segments(&p, 2)[1].asset_in, Seconds::new(1, 15));
}

#[test]
fn linked_speed_reconciles_preexisting_audio_gap() {
    // A one-sided linked transition over an existing audio gap accumulates the
    // blend duration into that gap; speed must preserve the pre-existing part.
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let asset = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset")
        .0;
    p.timeline.add_track(TrackKind::Audio);
    let clip = |id, start, end| {
        Segment::Clip(Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(start),
            asset_out: Seconds::from_integer(end),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    p.timeline.tracks[0].segments = vec![clip(1, 0, 4), clip(2, 0, 4)];
    p.timeline.tracks[1].segments = vec![
        clip(3, 0, 4),
        Segment::Gap(crate::timeline::Gap {
            duration: Seconds::from_integer(2),
        }),
        clip(4, 0, 4),
    ];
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
    let long = Action::Transition {
        track: 0,
        at: 4.0,
        kind: Some(TransitionKind::Dissolve),
        len: Some(TransitionLen::Frames(90)),
    };
    run_action(&mut p, &mut h, &mut reg, &long, 4.0).unwrap();
    let Segment::Gap(gap) = &p.timeline.tracks[1].segments[1] else {
        panic!("audio gap after add: {:?}", p.timeline.tracks[1]);
    };
    assert_eq!(gap.duration, Seconds::from_integer(5), "2 s + 3 s blend");

    let depth = h.depth();
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &set_speed_action(1, Seconds::from_integer(2)),
        0.0,
    )
    .unwrap();
    assert!(out.changed, "{out:?}");
    assert_eq!(h.depth(), depth + 1);
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let frame = Seconds::new(1, 30);
    assert_eq!(transition(&p, 0).dur, frame);
    let Segment::Gap(gap) = &p.timeline.tracks[1].segments[1] else {
        panic!("audio gap after speed: {:?}", p.timeline.tracks[1]);
    };
    assert_eq!(
        gap.duration,
        Seconds::from_integer(2) + frame,
        "pre-existing gap is kept beside the new blend"
    );
    assert_eq!(
        clip_segments(&p, 0)[0].asset_out,
        clip_segments(&p, 1)[0].asset_out,
        "audio tail follows video"
    );
    let video_right = p.timeline.tracks[0].start_of(2);
    let audio_right = p.timeline.tracks[1].start_of(2);
    assert_eq!(
        audio_right,
        video_right + Seconds::from_integer(2),
        "the pre-existing offset stays intact"
    );
}

#[test]
fn linked_speed_reconciles_right_only_preexisting_gap() {
    // Right-only audio with a clip-left seam keeps its pre-existing gap and
    // the right clip on the seam; speed updates both linked heads in step.
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let asset = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset")
        .0;
    p.timeline.add_track(TrackKind::Audio);
    let clip = |id, start, end| {
        Segment::Clip(Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(start),
            asset_out: Seconds::from_integer(end),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    p.timeline.tracks[0].segments = vec![clip(1, 0, 4), clip(2, 0, 4)];
    p.timeline.tracks[1].segments = vec![
        clip(3, 0, 1),
        Segment::Gap(crate::timeline::Gap {
            duration: Seconds::from_integer(3),
        }),
        clip(4, 0, 4),
    ];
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
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let before = p.clone();
    let depth = h.depth();
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &set_speed_action(2, Seconds::from_integer(2)),
        0.0,
    )
    .unwrap();
    assert!(out.changed, "{out:?}");
    assert_eq!(h.depth(), depth + 1, "one undo entry");
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    assert_eq!(transition(&p, 0).dur, Seconds::new(1, 30));
    let video = clip_segments(&p, 0);
    let audio = clip_segments(&p, 1);
    assert_eq!(video[1].speed, Seconds::from_integer(2));
    assert_eq!(audio[1].speed, Seconds::from_integer(2));
    assert_eq!(
        video[1].asset_in, audio[1].asset_in,
        "audio head follows video"
    );
    assert_eq!(video[1].asset_in, Seconds::new(1, 15));
    assert_eq!(p.timeline.tracks[0].start_of(2), Seconds::from_integer(4));
    assert_eq!(p.timeline.tracks[1].start_of(2), Seconds::from_integer(4));
    assert_eq!(p.timeline.tracks[0].end(), Seconds::new(179, 30));
    assert_eq!(p.timeline.tracks[1].end(), Seconds::new(179, 30));
    let Segment::Gap(gap) = &p.timeline.tracks[1].segments[1] else {
        panic!("audio gap: {:?}", p.timeline.tracks[1]);
    };
    assert_eq!(gap.duration, Seconds::from_integer(3), "gap is unchanged");
    run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    assert_eq!(p.timeline.tracks, before.timeline.tracks);
    assert_eq!(h.depth(), depth);
}

#[test]
fn linked_speed_reconciles_right_only_edge_fade_gap() {
    // A black-left fade inserts its transition before the right clip, so the
    // audio gap grows/shrinks with the blend while both clips stay aligned.
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let asset = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset")
        .0;
    p.timeline.add_track(TrackKind::Audio);
    let clip = |id, start, end| {
        Segment::Clip(Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(start),
            asset_out: Seconds::from_integer(end),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    p.timeline.tracks[0].segments = vec![clip(1, 2, 6)];
    p.timeline.tracks[1].segments = vec![clip(2, 2, 6)];
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Link { clips: vec![1, 2] },
        0.0,
    )
    .unwrap();
    let fade = Action::Transition {
        track: 0,
        at: 0.0,
        kind: Some(TransitionKind::FadeBlack),
        len: Some(TransitionLen::Frames(90)),
    };
    run_action(&mut p, &mut h, &mut reg, &fade, 0.0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &set_speed_action(1, Seconds::from_integer(2)),
        0.0,
    )
    .unwrap();
    assert!(out.changed, "{out:?}");
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let frame = Seconds::new(1, 30);
    assert_eq!(transition(&p, 0).dur, frame);
    let audio_gap = &p.timeline.tracks[1].segments[0];
    assert!(
        matches!(audio_gap, Segment::Gap(g) if g.duration == frame),
        "audio gap follows the shrunk fade: {:?}",
        p.timeline.tracks[1]
    );
    assert_eq!(clip_segments(&p, 0)[0].asset_in, Seconds::new(31, 15));
    assert_eq!(clip_segments(&p, 1)[0].asset_in, Seconds::new(31, 15));
    assert_eq!(p.timeline.tracks[0].start_of(1), frame);
    assert_eq!(p.timeline.tracks[1].start_of(1), frame);
    assert_eq!(p.timeline.tracks[0].end(), p.timeline.tracks[1].end());
    let Segment::Clip(video_clip) = &p.timeline.tracks[0].segments[1] else {
        panic!("video clip");
    };
    let Segment::Clip(audio_clip) = &p.timeline.tracks[1].segments[1] else {
        panic!("audio clip");
    };
    assert_eq!(video_clip.speed, Seconds::from_integer(2));
    assert_eq!(audio_clip.speed, Seconds::from_integer(2));
}

#[test]
fn linked_speed_current_rate_is_noop() {
    let (mut p, reg, mut h) = setup();
    let mut reg = reg;
    run_action(&mut p, &mut h, &mut reg, &linked_add(), 4.0).unwrap();
    let before = p.clone();
    let depth = h.depth();
    for _ in 0..2 {
        let out = run_action(
            &mut p,
            &mut h,
            &mut reg,
            &set_speed_action(1, Seconds::from_integer(1)),
            0.0,
        )
        .unwrap();
        assert!(!out.changed, "{out:?}");
        assert_eq!(h.depth(), depth, "current rate adds no history");
        assert_eq!(p.timeline.tracks, before.timeline.tracks);
    }

    // Repeating an applied rate is also a no-op, not a second history entry.
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &set_speed_action(1, Seconds::from_integer(2)),
        0.0,
    )
    .unwrap();
    let after = p.clone();
    let depth = h.depth();
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &set_speed_action(1, Seconds::from_integer(2)),
        0.0,
    )
    .unwrap();
    assert!(!out.changed, "{out:?}");
    assert_eq!(h.depth(), depth);
    assert_eq!(p.timeline.tracks, after.timeline.tracks);
}

#[test]
fn linked_speed_ignores_owned_fade_beside_linked_clip() {
    // An owned full-clip fade is a transition-only span for an unlinked clip,
    // not a blend side of the linked neighbour even when asset/source line up.
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let asset = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset")
        .0;
    p.timeline.add_track(TrackKind::Audio);
    let clip = |id, start, end| {
        Segment::Clip(Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(start),
            asset_out: Seconds::from_integer(end),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    p.timeline.tracks[0].segments = vec![clip(1, 0, 4), clip(3, 4, 6)];
    p.timeline.tracks[1].segments = vec![clip(2, 0, 4)];
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Link { clips: vec![1, 2] },
        0.0,
    )
    .unwrap();
    let fade = Action::Transition {
        track: 0,
        at: 6.0,
        kind: Some(TransitionKind::FadeBlack),
        len: Some(TransitionLen::Frames(60)),
    };
    run_action(&mut p, &mut h, &mut reg, &fade, 0.0).unwrap();
    let depth = h.depth();
    let noop = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &set_speed_action(1, Seconds::from_integer(1)),
        0.0,
    )
    .unwrap();
    assert!(!noop.changed, "{noop:?}");
    assert_eq!(h.depth(), depth);

    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &set_speed_action(1, Seconds::from_integer(2)),
        0.0,
    )
    .unwrap();
    assert!(out.changed, "{out:?}");
    assert_eq!(h.depth(), depth + 1, "one history entry");
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    assert_eq!(clip_segments(&p, 0)[0].duration(), Seconds::from_integer(2));
    assert_eq!(clip_segments(&p, 1)[0].duration(), Seconds::from_integer(2));
    let Segment::Transition(t) = &p.timeline.tracks[0].segments[1] else {
        panic!("owned fade span stays in place");
    };
    assert_eq!(t.dur, Seconds::from_integer(2));
    assert_eq!(t.a.owner(), Some(3));
}

#[test]
fn linked_speed_refuses_mismatched_audio_gap_duration() {
    let (mut p, reg, mut h) = setup();
    let mut reg = reg;
    run_action(&mut p, &mut h, &mut reg, &linked_add(), 4.0).unwrap();
    let Segment::Gap(gap) = &mut p.timeline.tracks[2].segments[1] else {
        panic!("audio gap");
    };
    gap.duration = Seconds::new(1, 2);
    let before = p.clone();
    let depth = h.depth();
    let err = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &set_speed_action(1, Seconds::from_integer(2)),
        0.0,
    )
    .unwrap_err();
    assert!(matches!(err, EditError::LinkGroup(_, _)), "{err}");
    assert_eq!(p.timeline.tracks, before.timeline.tracks);
    assert_eq!(h.depth(), depth);
}

#[test]
fn linked_speed_refuses_missing_peer_video_transition() {
    let (mut p, reg, mut h) = setup();
    let mut reg = reg;
    run_action(&mut p, &mut h, &mut reg, &linked_add(), 4.0).unwrap();
    p.timeline.tracks[1]
        .segments
        .retain(|seg| !matches!(seg, Segment::Transition(_)));
    let before = p.clone();
    let depth = h.depth();
    let err = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &set_speed_action(2, Seconds::from_integer(2)),
        0.0,
    )
    .unwrap_err();
    assert!(matches!(err, EditError::LinkGroup(_, _)), "{err}");
    assert_eq!(p.timeline.tracks, before.timeline.tracks);
    assert_eq!(h.depth(), depth);
}

#[test]
fn unlinked_speed_keeps_ordinary_transition_path() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let asset = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset")
        .0;
    let clip = |id, start, end| {
        Segment::Clip(Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(start),
            asset_out: Seconds::from_integer(end),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    p.timeline.tracks[0].segments = vec![clip(1, 0, 2), clip(2, 0, 2)];
    let mut h = History::default();
    let mut reg = None;
    let add = Action::Transition {
        track: 0,
        at: 2.0,
        kind: Some(TransitionKind::Dissolve),
        len: Some(TransitionLen::Frames(30)),
    };
    run_action(&mut p, &mut h, &mut reg, &add, 2.0).unwrap();
    let depth = h.depth();
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &set_speed_action(1, Seconds::from_integer(2)),
        0.0,
    )
    .unwrap();
    assert!(out.changed, "{out:?}");
    assert_eq!(h.depth(), depth + 1);
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    assert_eq!(transition(&p, 0).dur, Seconds::new(1, 30));
    let clips = clip_segments(&p, 0);
    assert_eq!(clips[0].duration(), Seconds::new(29, 30));
    assert_eq!(clips[1].duration(), Seconds::new(59, 30));
}
