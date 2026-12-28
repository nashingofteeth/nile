//! Right-only linked audio transition gaps: clip-left reuse, refusals and
//! mixed/duplicate peer restoration guards.

use super::*;
use crate::timeline::{Transition, TransitionSource};

#[test]
fn right_only_linked_transition_keeps_audio_on_seam_across_add_and_retime() {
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
        clip(3, 0, 2),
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
        &Action::Link { clips: vec![2, 4] },
        0.0,
    )
    .unwrap();
    let add = Action::Transition {
        track: 0,
        at: 4.0,
        kind: Some(TransitionKind::Dissolve),
        len: Some(TransitionLen::Frames(30)),
    };
    run_action(&mut p, &mut h, &mut reg, &add, 4.0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let video = &p.timeline.tracks[0].segments;
    let audio = &p.timeline.tracks[1].segments;
    assert_eq!(video.len(), 3);
    assert_eq!(audio.len(), 3);
    let Segment::Transition(t) = &video[1] else {
        panic!("video transition");
    };
    assert_eq!(t.dur, Seconds::from_integer(1));
    assert!(matches!(&audio[1], Segment::Gap(g) if g.duration == Seconds::from_integer(2)));
    let Segment::Clip(vb) = &video[2] else {
        panic!("right video clip");
    };
    let Segment::Clip(ab) = &audio[2] else {
        panic!("right audio clip");
    };
    assert_eq!((vb.asset_in, ab.asset_in), (1.into(), 1.into()));
    assert_eq!(p.timeline.tracks[0].start_of(2), Seconds::from_integer(4));
    assert_eq!(p.timeline.tracks[1].start_of(2), Seconds::from_integer(4));
    assert_eq!(p.timeline.tracks[0].end(), Seconds::from_integer(7));
    assert_eq!(p.timeline.tracks[1].end(), Seconds::from_integer(7));

    let retime = Action::Transition {
        track: 0,
        at: 4.0,
        kind: None,
        len: Some(TransitionLen::Frames(60)),
    };
    run_action(&mut p, &mut h, &mut reg, &retime, 4.0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let Segment::Transition(t) = &p.timeline.tracks[0].segments[1] else {
        panic!("retimed transition");
    };
    assert_eq!(t.dur, Seconds::from_integer(2));
    let audio = &p.timeline.tracks[1].segments;
    assert!(matches!(&audio[1], Segment::Gap(g) if g.duration == Seconds::from_integer(2)));
    let Segment::Clip(ab) = &audio[2] else {
        panic!("right audio clip");
    };
    assert_eq!(ab.asset_in, Seconds::from_integer(2));
    assert_eq!(p.timeline.tracks[0].end(), Seconds::from_integer(6));
    assert_eq!(p.timeline.tracks[1].end(), Seconds::from_integer(6));

    let before = p.clone();
    let depth = h.depth();
    let too_long = Action::Transition {
        track: 0,
        at: 4.0,
        kind: None,
        len: Some(TransitionLen::Frames(90)),
    };
    let err = run_action(&mut p, &mut h, &mut reg, &too_long, 4.0).unwrap_err();
    assert!(matches!(err, EditError::LinkGroup(_, _)), "{err}");
    assert_eq!(p.timeline.tracks, before.timeline.tracks);
    assert_eq!(h.depth(), depth);
}

#[test]
fn right_only_linked_transition_refuses_missing_or_short_gap() {
    for (gap, frames) in [(None, 30i64), (Some(1), 60)] {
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
        p.timeline.tracks[1].segments = if let Some(gap) = gap {
            vec![
                clip(3, 0, 3),
                Segment::Gap(crate::timeline::Gap {
                    duration: Seconds::from_integer(gap),
                }),
                clip(4, 0, 4),
            ]
        } else {
            vec![clip(3, 0, 4), clip(4, 0, 4)]
        };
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
        let before = p.clone();
        let depth = h.depth();
        let add = Action::Transition {
            track: 0,
            at: 4.0,
            kind: Some(TransitionKind::Dissolve),
            len: Some(TransitionLen::Frames(frames)),
        };
        let err = run_action(&mut p, &mut h, &mut reg, &add, 4.0).unwrap_err();
        assert!(matches!(err, EditError::LinkGroup(_, _)), "{err}");
        assert_eq!(p.timeline.tracks, before.timeline.tracks);
        assert_eq!(h.depth(), depth);
    }
}

#[test]
fn linked_transition_refuses_mixed_left_black_peers() {
    // One video peer sits beside a clip and another beside a gap/black side;
    // mapping the same blend would move their right clips to different times.
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let asset = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset")
        .0;
    p.timeline.add_track(TrackKind::Video);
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
    let gap = || {
        Segment::Gap(crate::timeline::Gap {
            duration: Seconds::from_integer(4),
        })
    };
    p.timeline.tracks[0].segments = vec![clip(1, 0, 4), clip(2, 0, 4)];
    p.timeline.tracks[1].segments = vec![gap(), clip(3, 0, 4)];
    p.timeline.tracks[2].segments = vec![gap(), clip(4, 0, 4)];
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Link {
            clips: vec![2, 3, 4],
        },
        0.0,
    )
    .unwrap();
    let before = p.clone();
    let depth = h.depth();
    let add = Action::Transition {
        track: 0,
        at: 4.0,
        kind: Some(TransitionKind::Dissolve),
        len: Some(TransitionLen::Frames(30)),
    };
    let err = run_action(&mut p, &mut h, &mut reg, &add, 4.0).unwrap_err();
    assert!(matches!(err, EditError::LinkGroup(_, _)), "{err}");
    assert_eq!(p.timeline.tracks, before.timeline.tracks);
    assert_eq!(h.depth(), depth);
}

#[test]
fn linked_delete_refuses_mixed_left_peer_restoration() {
    // A pre-existing version allowed mixed clip-left/black-left peers sharing
    // a right-only audio member; removing both must refuse rather than restore
    // the right audio head twice with conflicting gap adjustments.
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let asset = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset")
        .0;
    p.timeline.add_track(TrackKind::Video);
    p.timeline.add_track(TrackKind::Audio);
    let link = crate::project::LinkId::new(1).unwrap();
    let clip = |id, start, end, link| {
        Segment::Clip(Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(start),
            asset_out: Seconds::from_integer(end),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link,
        })
    };
    let side = |start, end| TransitionSource::Clip {
        asset,
        src_in: Seconds::from_integer(start),
        src_out: Seconds::from_integer(end),
        effects: Vec::new(),
        owner: None,
    };
    let gap4 = || {
        Segment::Gap(crate::timeline::Gap {
            duration: Seconds::from_integer(4),
        })
    };
    p.timeline.tracks[0].segments = vec![
        clip(1, 0, 3, None),
        Segment::Transition(Transition {
            id: 5,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: side(3, 4),
            b: side(0, 1),
        }),
        clip(2, 1, 4, Some(link)),
    ];
    p.timeline.tracks[1].segments = vec![
        gap4(),
        Segment::Transition(Transition {
            id: 6,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Black,
            b: side(0, 1),
        }),
        clip(3, 1, 4, Some(link)),
    ];
    p.timeline.tracks[2].segments = vec![gap4(), clip(4, 1, 4, Some(link))];
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let before = p.clone();
    let mut h = History::default();
    let mut reg = None;
    let del = Action::Delete {
        track: 0,
        target: Target::Clip(1),
        ripple: false,
    };
    let err = run_action(&mut p, &mut h, &mut reg, &del, 0.0).unwrap_err();
    assert!(
        matches!(&err, EditError::LinkGroup(_, msg) if msg.contains("left sides disagree")),
        "{err}"
    );
    assert_eq!(p.timeline.tracks, before.timeline.tracks);
    assert_eq!(h.depth(), 0);
}

#[test]
fn linked_delete_dedups_duplicate_right_audio_restore() {
    // Two transitions with different left links share the same right link and
    // right-only audio member: restoration must restore that head once.
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let asset = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset")
        .0;
    p.timeline.add_track(TrackKind::Video);
    p.timeline.add_track(TrackKind::Audio);
    p.timeline.add_track(TrackKind::Video);
    let right = crate::project::LinkId::new(1).unwrap();
    let left_a = crate::project::LinkId::new(2).unwrap();
    let left_b = crate::project::LinkId::new(3).unwrap();
    let clip = |id, start, end, link| {
        Segment::Clip(Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(start),
            asset_out: Seconds::from_integer(end),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link,
        })
    };
    let side = |start, end| TransitionSource::Clip {
        asset,
        src_in: Seconds::from_integer(start),
        src_out: Seconds::from_integer(end),
        effects: Vec::new(),
        owner: None,
    };
    let transition = |id| {
        Segment::Transition(Transition {
            id,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: side(3, 4),
            b: side(0, 1),
        })
    };
    let gap4 = || {
        Segment::Gap(crate::timeline::Gap {
            duration: Seconds::from_integer(4),
        })
    };
    p.timeline.tracks[0].segments = vec![
        clip(1, 0, 3, Some(left_a)),
        transition(8),
        clip(2, 1, 4, Some(right)),
    ];
    p.timeline.tracks[1].segments = vec![
        clip(3, 0, 3, Some(left_b)),
        transition(9),
        clip(4, 1, 4, Some(right)),
    ];
    p.timeline.tracks[2].segments = vec![gap4(), clip(5, 1, 4, Some(right))];
    let fade_out = |id| {
        Segment::Transition(Transition {
            id,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::FadeBlack,
            a: side(3, 4),
            b: TransitionSource::Black,
        })
    };
    p.timeline.tracks[3].segments = vec![
        clip(6, 0, 3, Some(left_a)),
        fade_out(10),
        Segment::Gap(crate::timeline::Gap {
            duration: Seconds::from_integer(1),
        }),
        clip(7, 0, 3, Some(left_b)),
        fade_out(11),
    ];
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let mut h = History::default();
    let mut reg = None;
    let del = Action::DeleteRange {
        track: 0,
        start: 1,
        end: 1,
        ripple: true,
    };
    run_action(&mut p, &mut h, &mut reg, &del, 0.0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let Segment::Clip(audio) = &p.timeline.tracks[2].segments[1] else {
        panic!("right audio clip: {:?}", p.timeline.tracks[2]);
    };
    assert_eq!(audio.asset_in, Seconds::from_integer(0));
    assert_eq!(audio.asset_out, Seconds::from_integer(4));
    assert!(
        matches!(&p.timeline.tracks[2].segments[0], Segment::Gap(g) if g.duration == Seconds::from_integer(4)),
        "clip-left gap stays unchanged"
    );
    for track in p.timeline.tracks.iter().take(3) {
        assert_eq!(track.end(), Seconds::from_integer(8));
    }
}

#[test]
fn linked_delete_refuses_conflicting_duplicate_right_audio_restore() {
    // Two different left links share the same right link/audio member; one
    // left link has audio on the right audio track so its gap adjustment
    // conflicts with the other left link's clip-left gap. Restoration must
    // refuse before applying any op.
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let asset = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset")
        .0;
    p.timeline.add_track(TrackKind::Video);
    p.timeline.add_track(TrackKind::Audio);
    p.timeline.add_track(TrackKind::Video);
    let right = crate::project::LinkId::new(1).unwrap();
    let left_a = crate::project::LinkId::new(2).unwrap();
    let left_b = crate::project::LinkId::new(3).unwrap();
    let clip = |id, start, end, link| {
        Segment::Clip(Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(start),
            asset_out: Seconds::from_integer(end),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link,
        })
    };
    let side = |start, end| TransitionSource::Clip {
        asset,
        src_in: Seconds::from_integer(start),
        src_out: Seconds::from_integer(end),
        effects: Vec::new(),
        owner: None,
    };
    let transition = |id| {
        Segment::Transition(Transition {
            id,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: side(3, 4),
            b: side(0, 1),
        })
    };
    let fade_out = |id| {
        Segment::Transition(Transition {
            id,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::FadeBlack,
            a: side(3, 4),
            b: TransitionSource::Black,
        })
    };
    let gap4 = || {
        Segment::Gap(crate::timeline::Gap {
            duration: Seconds::from_integer(4),
        })
    };
    p.timeline.tracks[0].segments = vec![
        clip(1, 0, 3, Some(left_a)),
        transition(8),
        clip(2, 1, 4, Some(right)),
    ];
    p.timeline.tracks[1].segments = vec![
        clip(3, 0, 3, Some(left_b)),
        transition(9),
        clip(4, 1, 4, Some(right)),
    ];
    p.timeline.tracks[2].segments = vec![
        clip(12, 0, 4, Some(left_b)),
        gap4(),
        clip(5, 1, 4, Some(right)),
    ];
    p.timeline.tracks[3].segments = vec![
        clip(6, 0, 3, Some(left_a)),
        fade_out(10),
        Segment::Gap(crate::timeline::Gap {
            duration: Seconds::from_integer(1),
        }),
        clip(7, 0, 3, Some(left_b)),
        fade_out(11),
    ];
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let before = p.clone();
    let mut h = History::default();
    let mut reg = None;
    let del = Action::DeleteRange {
        track: 0,
        start: 1,
        end: 1,
        ripple: true,
    };
    let err = run_action(&mut p, &mut h, &mut reg, &del, 0.0).unwrap_err();
    assert!(
        matches!(&err, EditError::LinkGroup(_, msg) if msg.contains("layouts disagree")),
        "{err}"
    );
    assert_eq!(p.timeline.tracks, before.timeline.tracks);
    assert_eq!(h.depth(), 0);
}

#[test]
fn linked_delete_refuses_duplicate_right_audio_restore_with_differing_duration() {
    // Direct restoration guard for two clip-left transitions of different
    // lengths sharing the right link/audio member: the duplicate right audio
    // restore durations disagree, so restoration refuses rather than restoring
    // one arbitrary duration.
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let asset = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset")
        .0;
    p.timeline.add_track(TrackKind::Video);
    p.timeline.add_track(TrackKind::Audio);
    p.timeline.add_track(TrackKind::Video);
    let right = crate::project::LinkId::new(1).unwrap();
    let left_a = crate::project::LinkId::new(2).unwrap();
    let left_b = crate::project::LinkId::new(3).unwrap();
    let clip = |id, start, end, link| {
        Segment::Clip(Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(start),
            asset_out: Seconds::from_integer(end),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link,
        })
    };
    let side = |start, end| TransitionSource::Clip {
        asset,
        src_in: Seconds::from_integer(start),
        src_out: Seconds::from_integer(end),
        effects: Vec::new(),
        owner: None,
    };
    let transition = |id, dur, a, b| {
        Segment::Transition(Transition {
            id,
            dur,
            kind: TransitionKind::Dissolve,
            a,
            b,
        })
    };
    let gap4 = || {
        Segment::Gap(crate::timeline::Gap {
            duration: Seconds::from_integer(4),
        })
    };
    p.timeline.tracks[0].segments = vec![
        clip(1, 0, 3, Some(left_a)),
        transition(8, Seconds::from_integer(1), side(3, 4), side(0, 1)),
        clip(2, 1, 4, Some(right)),
    ];
    p.timeline.tracks[1].segments = vec![
        clip(3, 0, 2, Some(left_b)),
        transition(9, Seconds::from_integer(2), side(2, 4), side(0, 2)),
        clip(4, 2, 5, Some(right)),
    ];
    p.timeline.tracks[2].segments = vec![gap4(), clip(5, 1, 4, Some(right))];
    p.timeline.tracks[3].segments = vec![clip(6, 0, 4, Some(left_a)), clip(7, 0, 4, Some(left_b))];
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let mut post = p.clone();
    post.timeline.tracks[0].segments =
        vec![clip(1, 0, 4, Some(left_a)), clip(2, 0, 4, Some(right))];
    post.timeline.tracks[1].segments =
        vec![clip(3, 0, 4, Some(left_b)), clip(4, 0, 5, Some(right))];
    let before = post.clone();
    let err = crate::action::run::restore_removed_transitions(&p, &mut post).unwrap_err();
    assert!(
        matches!(&err, EditError::LinkGroup(_, msg) if msg.contains("layouts disagree")),
        "{err}"
    );
    assert_eq!(post.timeline.tracks, before.timeline.tracks);
}
