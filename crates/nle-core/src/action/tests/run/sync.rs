//! Base-track sync: followers shift/remove the same span.

use super::*;

// `track_shift` compares exact prefix sums. At an extreme rate the edited
// track can hold a segment (`2 - 1/i64::MAX`) whose exact duration exceeds
// the rational grid even though each neighbour validates; the sync planner
// must return `TooLong`, not panic in `Track::start_of`.
#[test]
fn track_shift_refuses_an_unrepresentable_prefix_sum() {
    let clip = |asset_in: Seconds, asset_out: Seconds| {
        Segment::Clip(Clip {
            id: 1,
            asset: 1,
            asset_in,
            asset_out,
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
        })
    };
    let old = Track {
        kind: TrackKind::Video,
        muted: false,
        segments: vec![clip(Seconds::from_integer(0), Seconds::from_integer(2))],
    };
    let new = Track {
        kind: TrackKind::Video,
        muted: false,
        segments: vec![clip(Seconds::new(1, i64::MAX), Seconds::from_integer(2))],
    };
    assert!(matches!(
        track_shift(&old, &new),
        Err(EditError::TooLong(MAX_TIMELINE_SECONDS))
    ));
}
// A ripple insert is an insert edit for the whole timeline: a separate
// audio/overlay track gets the same gap, so it stays in sync. One undo
// restores every shifted track.
#[test]
fn a_ripple_insert_shifts_every_track() {
    let mut p = fixture();
    let ai = p.timeline.add_track(TrackKind::Audio);
    let a = p.media[0].id;
    p.timeline.track_mut(ai).unwrap().segments = vec![Segment::Clip(Clip {
        id: 99,
        asset: a,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(2),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    })];
    let pasted = Segment::Clip(Clip {
        id: 0,
        asset: a,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(1),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    });
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Paste {
            track: 0,
            at: 0.0,
            ripple: true,
            segment: Some(pasted),
        },
        0.0,
    )
    .unwrap();

    let audio = &p.timeline.track(ai).unwrap().segments;
    assert!(
        matches!(audio.first(), Some(Segment::Gap(g)) if g.duration == Seconds::from_integer(1)),
        "the audio track takes a 1 s gap: {audio:?}"
    );
    assert_eq!(
        p.timeline.track(ai).unwrap().start_of(1),
        Seconds::from_integer(1),
        "the audio clip moved with the insert"
    );
    assert_eq!(h.depth(), 1, "the multi-track edit is one undo entry");

    run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    assert!(
        matches!(p.timeline.track(ai).unwrap().segments.first(), Some(Segment::Clip(c)) if c.id == 99),
        "undo restores the audio track"
    );
    assert_eq!(h.depth(), 0);
}

fn sync_pair() -> (Project, usize) {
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
        })
    };
    // Base: [0..2][2..4]; audio: one 4 s clip.
    p.timeline.video_track_mut().unwrap().segments = vec![clip(1, 0, 2), clip(2, 2, 4)];
    let ai = p.timeline.add_track(TrackKind::Audio);
    p.timeline.track_mut(ai).unwrap().segments = vec![clip(99, 0, 4)];
    (p, ai)
}

fn total(track: &crate::timeline::Track) -> Seconds {
    track.end()
}

// A full id space must not refuse an edit whose sync only shifts/removes. The
// sync cursor is `None` until a split actually takes an id.
fn last_id_sync_project(audio: bool) -> Project {
    let last = u32::MAX - 1;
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
        })
    };
    p.timeline.video_track_mut().unwrap().segments =
        vec![clip(last, 0, 2), clip(2, 2, 4), clip(3, 4, 6)];
    if audio {
        let ai = p.timeline.add_track(TrackKind::Audio);
        p.timeline.track_mut(ai).unwrap().segments = vec![clip(99, 0, 6)];
    }
    p
}

#[test]
fn a_base_edit_at_the_last_id_needs_a_sync_id_only_for_a_split() {
    let last = u32::MAX - 1;
    let edits = [
        Action::TrimOut {
            track: 0,
            at: 1.0,
            ripple: true,
            target: None,
        },
        Action::Delete {
            track: 0,
            target: Target::Clip(2),
            ripple: true,
        },
    ];

    for edit in &edits {
        let mut p = last_id_sync_project(false);
        let mut reg = None;
        run(&mut p, &mut reg, edit).expect("no sync split, so no id is needed");
        assert!(
            p.timeline
                .video_track()
                .unwrap()
                .segments
                .iter()
                .any(|segment| matches!(segment, Segment::Clip(clip) if clip.id == last)),
            "the last id survives the edit"
        );
    }

    let gap = Segment::Gap(Gap {
        duration: Seconds::from_integer(1),
    });
    let mut p = last_id_sync_project(false);
    let mut reg = None;
    run(
        &mut p,
        &mut reg,
        &Action::Paste {
            track: 0,
            at: 6.0,
            ripple: true,
            segment: Some(gap),
        },
    )
    .expect("a gap append needs no id");

    // A second track straddled by the removed span must be split, and that
    // split is the only thing that needs the exhausted id.
    for edit in &edits {
        let mut p = last_id_sync_project(true);
        let before = p.timeline.clone();
        let mut reg = None;
        assert!(matches!(
            run(&mut p, &mut reg, edit),
            Err(EditError::Project(ProjectError::IdExhausted("clip", id))) if id == last
        ));
        assert_eq!(p.timeline, before, "a failed sync applies nothing");
    }

    // The growth arm goes through `ripple_other_tracks`: inserting at 2.0
    // splits the audio clip 0..6, so a full id space must be fatal there too,
    // not a skip that leaves the tracks out of sync.
    let mut p = last_id_sync_project(true);
    let before = p.timeline.clone();
    let mut reg = None;
    assert!(matches!(
        run(
            &mut p,
            &mut reg,
            &Action::InsertGap {
                track: 0,
                at: 2.0,
                len: GapLen::Frames(30),
            },
        ),
        Err(EditError::Project(ProjectError::IdExhausted("clip", id))) if id == last
    ));
    assert_eq!(p.timeline, before, "a failed growth sync applies nothing");
}

#[test]
fn a_ripple_delete_shifts_every_track() {
    let (mut p, ai) = sync_pair();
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

    let audio = &p.timeline.track(ai).unwrap().segments;
    assert_eq!(
        audio.len(),
        1,
        "the audio clip is cut, not shifted: {audio:?}"
    );
    assert_eq!(
        p.timeline.track(ai).unwrap().start_of(0),
        Seconds::from_integer(0)
    );
    assert_eq!(
        total(p.timeline.track(ai).unwrap()),
        Seconds::from_integer(2)
    );
    assert!(
        matches!(audio.first(), Some(Segment::Clip(c)) if c.asset_in == Seconds::from_integer(2)),
        "the surviving audio starts at its source 2 s mark: {audio:?}"
    );
    assert_eq!(h.depth(), 1, "one undo entry for both tracks");

    run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    assert_eq!(
        total(p.timeline.track(ai).unwrap()),
        Seconds::from_integer(4),
        "undo restores the audio span"
    );
    assert_eq!(p.timeline.video_track().unwrap().segments.len(), 2);
}

#[test]
fn a_ripple_trim_shifts_every_track() {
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
    let audio = &p.timeline.track(ai).unwrap().segments;
    assert_eq!(audio.len(), 2, "the middle second is removed: {audio:?}");
    assert_eq!(
        p.timeline.track(ai).unwrap().start_of(1),
        Seconds::from_integer(1)
    );
    assert!(
        matches!(&audio[1], Segment::Clip(c) if c.asset_in == Seconds::from_integer(2)),
        "{audio:?}"
    );
}

#[test]
fn a_speed_change_shifts_every_track() {
    let (mut p, ai) = sync_pair();
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::SetSpeed {
            track: 0,
            clip: 1,
            rate: Seconds::from_integer(2),
        },
        0.0,
    )
    .unwrap();
    assert_eq!(
        total(p.timeline.track(ai).unwrap()),
        Seconds::from_integer(3)
    );
    let audio = &p.timeline.track(ai).unwrap().segments;
    assert_eq!(
        audio.len(),
        2,
        "the retime frees the second second: {audio:?}"
    );
}

#[test]
fn an_inserted_gap_shifts_every_track() {
    let (mut p, ai) = sync_pair();
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::InsertGap {
            track: 0,
            at: 0.0,
            len: GapLen::Frames(30),
        },
        0.0,
    )
    .unwrap();
    let audio = &p.timeline.track(ai).unwrap().segments;
    assert_eq!(
        total(p.timeline.track(ai).unwrap()),
        Seconds::from_integer(5)
    );
    assert!(
        matches!(audio.first(), Some(Segment::Gap(g)) if g.duration == Seconds::from_integer(1)),
        "the audio starts with the inserted second: {audio:?}"
    );
    assert!(
        matches!(&audio[1], Segment::Clip(c) if c.asset_in == Seconds::from_integer(0)),
        "{audio:?}"
    );
}

#[test]
fn extend_out_shifts_at_the_old_end() {
    let (mut p, ai) = sync_pair();
    // Give the audio track material after the extend point, so the shift is
    // visible; a shorter track ending at the shift point needs no padding.
    p.timeline
        .track_mut(ai)
        .unwrap()
        .segments
        .push(Segment::Clip(Clip {
            id: 100,
            asset: 1,
            asset_in: Seconds::from_integer(4),
            asset_out: Seconds::from_integer(6),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
        }));
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Extend {
            track: 0,
            target: Target::Clip(2),
            edge: Edge::Out,
            to: 5.0,
            ripple: true,
        },
        4.0,
    )
    .unwrap();
    let audio = &p.timeline.track(ai).unwrap().segments;
    assert_eq!(
        total(p.timeline.track(ai).unwrap()),
        Seconds::from_integer(7)
    );
    assert!(
        matches!(&audio[1], Segment::Gap(g) if g.duration == Seconds::from_integer(1)),
        "the tail grows into a gap on the audio track: {audio:?}"
    );
    assert_eq!(
        p.timeline.track(ai).unwrap().start_of(2),
        Seconds::from_integer(5),
        "the audio after the old end shifted by one second"
    );
}

#[test]
fn extend_in_shifts_at_the_clip_start() {
    let (mut p, ai) = sync_pair();
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Extend {
            track: 0,
            target: Target::Clip(2),
            edge: Edge::In,
            to: 1.0,
            ripple: true,
        },
        2.0,
    )
    .unwrap();
    assert_eq!(
        total(p.timeline.track(ai).unwrap()),
        Seconds::from_integer(5)
    );
    let audio = &p.timeline.track(ai).unwrap().segments;
    assert!(
        matches!(&audio[0], Segment::Clip(c) if c.asset_out == Seconds::from_integer(2)),
        "{audio:?}"
    );
    assert!(
        matches!(&audio[1], Segment::Gap(g) if g.duration == Seconds::from_integer(1)),
        "the head grows into a gap at the clip start: {audio:?}"
    );
    assert!(
        matches!(&audio[2], Segment::Clip(c) if c.asset_in == Seconds::from_integer(2)),
        "{audio:?}"
    );
}

fn clip_ids(p: &Project) -> Vec<(usize, u32)> {
    p.timeline
        .tracks
        .iter()
        .enumerate()
        .flat_map(|(ti, t)| {
            t.segments.iter().filter_map(move |s| match s {
                Segment::Clip(c) => Some((ti, c.id)),
                Segment::Transition(t) => Some((ti, t.id)),
                Segment::Gap(_) => None,
            })
        })
        .collect()
}

fn assert_ids_unique(p: &Project) {
    let ids = clip_ids(p);
    let mut sorted = ids.iter().map(|&(_, id)| id).collect::<Vec<_>>();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(
        sorted.len(),
        ids.len(),
        "clip ids must stay unique across tracks (a split on one track must \
         not reuse an id the base edit just handed out): {ids:?}"
    );
}

// The sync ripple plans its gap inserts against the pre-edit project, so its
// split halves must draw ids past the ones the base edit already took. With a
// shared counter a clip-addressed action (`--clip`, `x`, extend) finds the
// wrong track (`resolve_track` takes the first match).
#[test]
fn a_synced_gap_split_keeps_clip_ids_unique() {
    let (mut p, _) = sync_pair();
    let mut h = History::default();
    let mut reg = None;
    // `at` 1 s is inside the audio clip too, so both tracks split.
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::InsertGap {
            track: 0,
            at: 1.0,
            len: GapLen::Frames(30),
        },
        1.0,
    )
    .unwrap();
    assert_ids_unique(&p);
}

#[test]
fn a_synced_ripple_paste_keeps_clip_ids_unique() {
    let (mut p, _) = sync_pair();
    let mut h = History::default();
    let mut reg = None;
    let pasted = Segment::Clip(Clip {
        id: 0,
        asset: 1,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(1),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    });
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Paste {
            track: 0,
            at: 1.0,
            ripple: true,
            segment: Some(pasted),
        },
        1.0,
    )
    .unwrap();
    assert_ids_unique(&p);
}

// The audio track's split half is addressable by id: the delete lands on the
// audio track, not on the base clip that used to share its id.
#[test]
fn a_synced_split_half_deletes_on_its_own_track() {
    let (mut p, ai) = sync_pair();
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::InsertGap {
            track: 0,
            at: 1.0,
            len: GapLen::Frames(30),
        },
        1.0,
    )
    .unwrap();
    // The audio right half is the clip whose source starts at 1 s.
    let audio_id = p
        .timeline
        .track(ai)
        .unwrap()
        .segments
        .iter()
        .find_map(|s| match s {
            Segment::Clip(c) if c.asset_in == Seconds::from_integer(1) => Some(c.id),
            _ => None,
        })
        .expect("the audio track split at 1 s");
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Delete {
            track: ai,
            target: Target::Clip(audio_id),
            ripple: false,
        },
        2.0,
    )
    .unwrap();
    assert!(
        !p.timeline
            .track(ai)
            .unwrap()
            .segments
            .iter()
            .any(|s| matches!(s, Segment::Clip(c) if c.asset_in == Seconds::from_integer(1))),
        "the delete removed the audio split half: {:?}",
        p.timeline.track(ai).unwrap().segments
    );
    // The base track still has both halves (ids 1 and the split's fresh id).
    assert_eq!(
        p.timeline.video_track().unwrap().segments.len(),
        4,
        "the base track was untouched: {:?}",
        p.timeline.video_track().unwrap().segments
    );
}

// An overlay track is not the master sequence: a ripple insert there must
// not push the base video track.
#[test]
fn a_ripple_insert_on_an_overlay_stays_local() {
    let mut p = fixture();
    let vi = p.timeline.add_track(TrackKind::Video);
    let a = p.media[0].id;
    let base_before = p.timeline.track(0).unwrap().segments.clone();
    let pasted = Segment::Clip(Clip {
        id: 0,
        asset: a,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(1),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    });
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Paste {
            track: vi,
            at: 0.0,
            ripple: true,
            segment: Some(pasted),
        },
        0.0,
    )
    .unwrap();
    assert_eq!(
        p.timeline.track(0).unwrap().segments,
        base_before,
        "the base track stays put"
    );
    assert_eq!(p.timeline.track(vi).unwrap().segments.len(), 1);
}

// An overwrite paste is deliberately track-local: it does not shift the
// timeline, so separate tracks must keep their positions.
#[test]
fn an_overwrite_paste_leaves_other_tracks_alone() {
    let mut p = fixture();
    let ai = p.timeline.add_track(TrackKind::Audio);
    let a = p.media[0].id;
    let audio_before = vec![Segment::Clip(Clip {
        id: 99,
        asset: a,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(2),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    })];
    p.timeline.track_mut(ai).unwrap().segments = audio_before.clone();
    let pasted = Segment::Clip(Clip {
        id: 0,
        asset: a,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(1),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    });
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Paste {
            track: 0,
            at: 0.0,
            ripple: false,
            segment: Some(pasted),
        },
        0.0,
    )
    .unwrap();
    assert_eq!(p.timeline.track(ai).unwrap().segments, audio_before);
}
#[test]
fn a_length_change_on_an_overlay_stays_local() {
    let (mut p, ai) = sync_pair();
    let vi = p.timeline.add_track(TrackKind::Video);
    p.timeline.track_mut(vi).unwrap().segments = vec![Segment::Clip(Clip {
        id: 200,
        asset: 1,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(2),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    })];
    let base_before = p.timeline.track(0).unwrap().segments.clone();
    let audio_before = p.timeline.track(ai).unwrap().segments.clone();
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Delete {
            track: vi,
            target: Target::At(0.5),
            ripple: true,
        },
        0.5,
    )
    .unwrap();
    assert_eq!(p.timeline.track(0).unwrap().segments, base_before);
    assert_eq!(p.timeline.track(ai).unwrap().segments, audio_before);
}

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

// A transition boundary on another track cannot be cut without guessing at
// its handles. The base edit still lands; the notice says sync was skipped.
#[test]
fn a_transition_boundary_skips_sync_with_a_notice() {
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
        })
    };
    // The base clip ends one frame inside the overlay's 1 s dissolve.
    p.timeline.video_track_mut().unwrap().segments = vec![clip(1, 0, 2)];
    let vi = p.timeline.add_track(TrackKind::Video);
    p.timeline.track_mut(vi).unwrap().segments = vec![clip(200, 0, 2), clip(201, 2, 4)];
    let batch = edit::add_transition(
        &p,
        vi,
        2.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    let mut th = History::default();
    th.apply(&mut p, batch, 0).unwrap();
    let overlay_before = p.timeline.track(vi).unwrap().segments.clone();
    let ts = p
        .timeline
        .track(vi)
        .unwrap()
        .segments
        .iter()
        .position(|s| matches!(s, Segment::Transition(_)))
        .map(|i| p.timeline.track(vi).unwrap().start_of(i))
        .unwrap();
    let base_end = ts + Seconds::new(1, 30);
    p.timeline.track_mut(0).unwrap().segments = vec![Segment::Clip(Clip {
        id: 1,
        asset: a,
        asset_in: Seconds::from_integer(0),
        asset_out: base_end,
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    })];

    let mut h = History::default();
    let mut reg = None;
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Delete {
            track: 0,
            target: Target::At(0.0),
            ripple: true,
        },
        0.0,
    )
    .unwrap();
    assert!(
        out.desc.contains("sync skipped"),
        "the notice names the skipped sync: {}",
        out.desc
    );
    assert_eq!(
        p.timeline.track(vi).unwrap().segments,
        overlay_before,
        "the overlay with the transition stayed put"
    );
    assert!(p.timeline.video_track().unwrap().segments.is_empty());
}
