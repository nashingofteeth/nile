//! Linked transitions and effects: video peers map, audio members compensate
//! with a gap, full-clip consume refuses, and effects fan out across video.

use super::*;
use crate::timeline::{Effect, Transition, TransitionSource};

pub(super) fn setup() -> (Project, Option<Register>, History) {
    setup_with(0)
}

fn setup_with(right_in: i64) -> (Project, Option<Register>, History) {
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
    let right = |id| clip(id, right_in, right_in + 4);
    p.timeline.tracks[0].segments = vec![clip(1, 0, 4), right(2)];
    p.timeline.tracks[1].segments = vec![clip(3, 0, 4), right(4)];
    p.timeline.tracks[2].segments = vec![clip(5, 0, 4), right(6)];
    let mut h = History::default();
    let mut reg = None;
    for clips in [&[1, 3, 5][..], &[2, 4, 6][..]] {
        run_action(
            &mut p,
            &mut h,
            &mut reg,
            &Action::Link {
                clips: clips.to_vec(),
            },
            0.0,
        )
        .unwrap();
    }
    (p, reg, h)
}

fn link_count(p: &Project) -> usize {
    p.timeline
        .tracks
        .iter()
        .flat_map(|t| t.segments.iter())
        .filter_map(|s| match s {
            Segment::Clip(c) => c.link,
            _ => None,
        })
        .collect::<std::collections::BTreeSet<_>>()
        .len()
}

pub(super) fn transition(p: &Project, track: usize) -> Transition {
    p.timeline.tracks[track]
        .segments
        .iter()
        .find_map(|s| match s {
            Segment::Transition(t) => Some(t.clone()),
            _ => None,
        })
        .unwrap_or_else(|| {
            panic!(
                "track {track} has no transition: {:?}",
                p.timeline.tracks[track]
            )
        })
}

pub(super) fn linked_add() -> Action {
    Action::Transition {
        track: 0,
        at: 4.0,
        kind: Some(TransitionKind::Dissolve),
        len: Some(TransitionLen::Frames(30)),
    }
}

#[test]
fn linked_transition_add_maps_video_peers_and_gap_compensates_audio() {
    let (mut p, reg, mut h) = setup();
    let before = p.clone();
    let mut reg = reg;
    let out = run_action(&mut p, &mut h, &mut reg, &linked_add(), 4.0).unwrap();
    assert!(out.changed, "{out:?}");
    assert!(out.desc.contains("linked"), "{}", out.desc);
    assert_eq!(out.playhead, Some(105), "midpoint of a 1 s blend at 3.5 s");
    for track in [0, 1] {
        let segs = &p.timeline.tracks[track].segments;
        assert_eq!(segs.len(), 3, "track {track}");
        let Segment::Clip(a) = &segs[0] else {
            panic!("left clip");
        };
        let Segment::Clip(b) = &segs[2] else {
            panic!("right clip");
        };
        assert_eq!(
            (a.asset_out, b.asset_in),
            (Seconds::from_integer(3), Seconds::from_integer(1))
        );
        let t = transition(&p, track);
        assert_eq!(t.dur, Seconds::from_integer(1));
    }
    let audio = &p.timeline.tracks[2].segments;
    assert_eq!(audio.len(), 3);
    let Segment::Gap(gap) = &audio[1] else {
        panic!("audio compensation gap: {audio:?}");
    };
    assert_eq!(gap.duration, Seconds::from_integer(1));
    assert_eq!(link_count(&p), 2);

    run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    assert_eq!(
        p.timeline.tracks, before.timeline.tracks,
        "one undo restores every member"
    );
}

#[test]
fn linked_transition_retime_and_kind_map_across_members_and_keep_audio_gap() {
    let (mut p, reg, mut h) = setup();
    let mut reg = reg;
    run_action(&mut p, &mut h, &mut reg, &linked_add(), 4.0).unwrap();
    let retime = Action::Transition {
        track: 0,
        at: 4.0,
        kind: None,
        len: Some(TransitionLen::Frames(60)),
    };
    let out = run_action(&mut p, &mut h, &mut reg, &retime, 4.0).unwrap();
    assert!(out.changed, "{out:?}");
    for track in [0, 1] {
        assert_eq!(transition(&p, track).dur, Seconds::from_integer(2));
        let Segment::Clip(a) = &p.timeline.tracks[track].segments[0] else {
            panic!("left clip");
        };
        let Segment::Clip(b) = &p.timeline.tracks[track].segments[2] else {
            panic!("right clip");
        };
        assert_eq!(
            (a.asset_out, b.asset_in),
            (Seconds::from_integer(2), Seconds::from_integer(2))
        );
    }
    let Segment::Gap(gap) = &p.timeline.tracks[2].segments[1] else {
        panic!("audio gap");
    };
    assert_eq!(gap.duration, Seconds::from_integer(2));
    let Segment::Clip(ab) = &p.timeline.tracks[2].segments[0] else {
        panic!("audio left clip");
    };
    let Segment::Clip(bb) = &p.timeline.tracks[2].segments[2] else {
        panic!("audio right clip");
    };
    assert_eq!(
        (ab.asset_out, bb.asset_in),
        (Seconds::from_integer(2), Seconds::from_integer(2))
    );

    let kind = Action::Transition {
        track: 0,
        at: 4.0,
        kind: Some(TransitionKind::Dip {
            color: crate::timeline::Rgb { r: 1, g: 2, b: 3 },
        }),
        len: None,
    };
    run_action(&mut p, &mut h, &mut reg, &kind, 4.0).unwrap();
    for track in [0, 1] {
        assert!(matches!(
            transition(&p, track).kind,
            TransitionKind::Dip { .. }
        ));
    }
    let Segment::Gap(gap) = &p.timeline.tracks[2].segments[1] else {
        panic!("audio gap");
    };
    assert_eq!(
        gap.duration,
        Seconds::from_integer(2),
        "kind edit leaves audio"
    );
    assert_eq!(link_count(&p), 2);
}

#[test]
fn linked_fade_cannot_consume_a_clip_whole() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let asset = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset")
        .0;
    p.timeline.add_track(TrackKind::Audio);
    for (ti, id) in [(0usize, 1u32), (1, 2)] {
        p.timeline.tracks[ti].segments = vec![Segment::Clip(Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(4),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })];
    }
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
    let before = p.clone();
    let err = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Transition {
            track: 0,
            at: 4.0,
            kind: Some(TransitionKind::FadeBlack),
            len: Some(TransitionLen::Frames(120)),
        },
        4.0,
    )
    .unwrap_err();
    assert!(matches!(err, EditError::LinkGroup(1, _)), "{err}");
    assert_eq!(p.timeline.tracks, before.timeline.tracks);
}

#[test]
fn linked_effects_fan_out_to_video_members_and_their_transition_sides() {
    let (mut p, reg, mut h) = setup();
    let mut reg = reg;
    let add = linked_add();
    run_action(&mut p, &mut h, &mut reg, &add, 4.0).unwrap();
    let crop = Action::AddEffect {
        track: 0,
        clip: 1,
        effect: Effect::crop(10.0, 10.0, 80.0, 80.0),
        index: None,
    };
    let out = run_action(&mut p, &mut h, &mut reg, &crop, 0.0).unwrap();
    assert!(out.changed && out.desc.contains("linked"), "{out:?}");
    for track in [0, 1] {
        let Segment::Clip(a) = &p.timeline.tracks[track].segments[0] else {
            panic!("left clip");
        };
        assert_eq!(a.effects.len(), 1, "track {track}");
        let t = transition(&p, track);
        let TransitionSource::Clip { effects, .. } = t.a else {
            panic!("clip side");
        };
        assert_eq!(
            effects, a.effects,
            "transition side carries the effect on track {track}"
        );
    }
    assert!(p.timeline.tracks[2].segments.iter().all(|s| match s {
        Segment::Clip(c) => c.effects.is_empty(),
        _ => true,
    }));
    run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    for track in [0, 1] {
        let Segment::Clip(a) = &p.timeline.tracks[track].segments[0] else {
            panic!("left clip");
        };
        assert!(
            a.effects.is_empty(),
            "undo removes the effect on track {track}"
        );
    }
    let _ = reg;
}

#[test]
fn linked_transition_delete_restores_video_and_audio_survivors() {
    let (mut p, reg, mut h) = setup();
    let mut reg = reg;
    let add = linked_add();
    run_action(&mut p, &mut h, &mut reg, &add, 4.0).unwrap();
    let del = Action::Delete {
        track: 0,
        target: Target::Clip(2),
        ripple: true,
    };
    let out = run_action(&mut p, &mut h, &mut reg, &del, 0.0).unwrap();
    assert!(out.changed, "{out:?}");
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    for (track, tr) in p.timeline.tracks.iter().enumerate().take(3) {
        let segs = &tr.segments;
        assert_eq!(segs.len(), 1, "track {track}: {segs:?}");
        let Segment::Clip(c) = &segs[0] else {
            panic!("survivor clip expected");
        };
        assert_eq!(c.asset_out, Seconds::from_integer(4), "track {track}");
        assert_eq!(c.asset_in, Seconds::from_integer(0), "track {track}");
    }
    run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    assert_eq!(p.timeline.tracks[0].segments.len(), 3);
    assert_eq!(p.timeline.tracks[2].segments.len(), 3);
}

#[test]
fn linked_range_around_a_blend_extracts_and_lifts_every_member() {
    let (mut p, reg, mut h) = setup();
    let mut reg = reg;
    let add = linked_add();
    run_action(&mut p, &mut h, &mut reg, &add, 4.0).unwrap();
    let extract = Action::DeleteRange {
        track: 0,
        start: 0,
        end: 0,
        ripple: true,
    };
    run_action(&mut p, &mut h, &mut reg, &extract, 0.0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    for (track, tr) in p.timeline.tracks.iter().enumerate().take(3) {
        let segs = &tr.segments;
        assert_eq!(segs.len(), 1, "track {track}: {segs:?}");
        let Segment::Clip(c) = &segs[0] else {
            panic!("remaining clip expected: {segs:?}");
        };
        assert_eq!(
            (c.asset_in, c.asset_out),
            (Seconds::from_integer(0), Seconds::from_integer(4)),
            "track {track}"
        );
    }
    run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    let lift = Action::DeleteRange {
        track: 0,
        start: 0,
        end: 0,
        ripple: false,
    };
    run_action(&mut p, &mut h, &mut reg, &lift, 0.0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    for (track, tr) in p.timeline.tracks.iter().enumerate().take(3) {
        let segs = &tr.segments;
        let last = segs.last().expect("segments");
        let Segment::Clip(b) = last else {
            panic!("right clip on track {track}: {segs:?}");
        };
        assert_eq!(b.asset_in, Seconds::from_integer(1), "track {track}");
        assert_eq!(b.asset_out, Seconds::from_integer(4), "track {track}");
        assert_eq!(segs.len(), 2, "gap + clip on track {track}: {segs:?}");
        assert!(matches!(&segs[0], Segment::Gap(g) if g.duration == Seconds::from_integer(4)));
    }
}

#[test]
fn linked_trim_beside_a_blend_keeps_audio_gap_and_video_blend_aligned() {
    let (mut p, reg, mut h) = setup_with(2);
    let mut reg = reg;
    let add = linked_add();
    run_action(&mut p, &mut h, &mut reg, &add, 4.0).unwrap();
    let trim = Action::TrimOut {
        track: 0,
        at: 2.0,
        ripple: false,
        target: Some(TrimTarget::Clip(1)),
    };
    run_action(&mut p, &mut h, &mut reg, &trim, 0.0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    for track in [0, 1] {
        let t = transition(&p, track);
        assert_eq!(t.dur, Seconds::from_integer(2), "grows into trimmed span");
        let Segment::Clip(a) = &p.timeline.tracks[track].segments[0] else {
            panic!("left clip");
        };
        assert_eq!(a.asset_out, Seconds::from_integer(2));
    }
    let audio = &p.timeline.tracks[2].segments;
    assert_eq!(audio.len(), 3);
    assert!(matches!(&audio[1], Segment::Gap(g) if g.duration == Seconds::from_integer(2)));
    let Segment::Clip(a) = &audio[0] else {
        panic!("audio left clip");
    };
    assert_eq!(a.asset_out, Seconds::from_integer(2));
}

#[test]
fn linked_edge_fades_compensate_only_their_single_side() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let asset = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset")
        .0;
    p.timeline.add_track(TrackKind::Audio);
    for (ti, id) in [(0usize, 1u32), (1, 2)] {
        p.timeline.tracks[ti].segments = vec![Segment::Clip(Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(2),
            asset_out: Seconds::from_integer(6),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })];
    }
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
    let fade_in = Action::Transition {
        track: 0,
        at: 0.0,
        kind: Some(TransitionKind::FadeBlack),
        len: Some(TransitionLen::Frames(30)),
    };
    run_action(&mut p, &mut h, &mut reg, &fade_in, 0.0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let video = &p.timeline.tracks[0].segments;
    assert!(matches!(video[0], Segment::Transition(_)));
    let Segment::Clip(vb) = &video[1] else {
        panic!("video clip after fade-in");
    };
    assert_eq!(vb.asset_in, Seconds::from_integer(3));
    let audio = &p.timeline.tracks[1].segments;
    assert!(matches!(&audio[0], Segment::Gap(g) if g.duration == Seconds::from_integer(1)));
    let Segment::Clip(ab) = &audio[1] else {
        panic!("audio clip after gap");
    };
    assert_eq!(ab.asset_in, Seconds::from_integer(3));
    run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    let fade_out = Action::Transition {
        track: 0,
        at: 4.0,
        kind: Some(TransitionKind::FadeBlack),
        len: Some(TransitionLen::Frames(30)),
    };
    run_action(&mut p, &mut h, &mut reg, &fade_out, 0.0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let video = &p.timeline.tracks[0].segments;
    let Segment::Clip(va) = &video[0] else {
        panic!("video clip before fade-out");
    };
    assert_eq!(va.asset_out, Seconds::from_integer(5));
    assert!(matches!(video[1], Segment::Transition(_)));
    let audio = &p.timeline.tracks[1].segments;
    let Segment::Clip(aa) = &audio[0] else {
        panic!("audio clip before gap");
    };
    assert_eq!(aa.asset_out, Seconds::from_integer(5));
    assert!(matches!(&audio[1], Segment::Gap(g) if g.duration == Seconds::from_integer(1)));
}

#[test]
fn linked_transition_refuses_mismatched_or_missing_audio_layout_without_editing() {
    let (mut p, reg, mut h) = setup_with(2);
    let mut reg = reg;
    let add = linked_add();
    run_action(&mut p, &mut h, &mut reg, &add, 4.0).unwrap();
    // Remove the audio gap compensation: retiming must refuse before any op.
    p.timeline.tracks[2]
        .segments
        .retain(|seg| !matches!(seg, Segment::Gap(_)));
    let before = p.clone();
    let depth = h.depth();
    let retime = Action::Transition {
        track: 0,
        at: 4.0,
        kind: None,
        len: Some(TransitionLen::Frames(60)),
    };
    let err = run_action(&mut p, &mut h, &mut reg, &retime, 4.0).unwrap_err();
    assert!(matches!(err, EditError::LinkGroup(_, _)), "{err}");
    assert_eq!(p.timeline.tracks, before.timeline.tracks);
    assert_eq!(h.depth(), depth);

    // Removing the peer video blend similarly refuses the edit.
    let (mut p, reg, mut h) = setup_with(2);
    let mut reg = reg;
    run_action(&mut p, &mut h, &mut reg, &add, 4.0).unwrap();
    p.timeline.tracks[1]
        .segments
        .retain(|seg| !matches!(seg, Segment::Transition(_)));
    let before = p.clone();
    let err = run_action(&mut p, &mut h, &mut reg, &retime, 4.0).unwrap_err();
    assert!(matches!(err, EditError::LinkGroup(_, _)), "{err}");
    assert_eq!(p.timeline.tracks, before.timeline.tracks);
}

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
