use super::*;
use crate::time::Seconds;
use crate::timeline::{Gap, MAX_TIMELINE_SECONDS, Segment, Track, TrackKind, TransitionKind};

#[test]
fn track_ops_target_the_chosen_track_only() {
    let mut p = two_track_fixture();
    let video_before = p.timeline.tracks[0].segments.clone();

    let mut h = History::default();
    let batch = trim_in_on(&p, 1, 1.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();

    assert_eq!(
        p.timeline.tracks[0].segments, video_before,
        "the video track is untouched"
    );
    // Audio track: [Gap 1][Clip #10 src 1..4]
    let audio = &p.timeline.tracks[1].segments;
    assert!(
        matches!(audio[0], Segment::Gap(_)),
        "the trimmed head became a gap"
    );
    let c = match &audio[1] {
        Segment::Clip(c) => c.clone(),
        Segment::Gap(_)
        | Segment::Transition(_)
        | Segment::Text(_)
        | Segment::Adjustment(_)
        | Segment::Sequence(_) => {
            panic!("expected the trimmed clip")
        }
    };
    assert_eq!((c.id, c.asset_in, c.asset_out), (10, 1.into(), 4.into()));

    // The history entry is track-scoped: undo restores only track 1.
    h.undo(&mut p).unwrap();
    assert!(matches!(
        &p.timeline.tracks[1].segments[0],
        Segment::Clip(c) if c.id == 10 && c.asset_in == Seconds::from_integer(0)
    ));
}

#[test]
fn split_on_edits_the_chosen_track() {
    let mut p = two_track_fixture();
    let video_before = p.timeline.tracks[0].segments.clone();

    let mut h = History::default();
    let batch = split_on(&p, 1, 2.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();

    assert_eq!(p.timeline.tracks[0].segments, video_before);
    let audio = &p.timeline.tracks[1].segments;
    assert_eq!(audio.len(), 2, "the audio clip split in two");
    match (&audio[0], &audio[1]) {
        (Segment::Clip(l), Segment::Clip(r)) => {
            assert_eq!((l.id, l.asset_in, l.asset_out), (10, 0.into(), 2.into()));
            assert_eq!((r.asset_in, r.asset_out), (2.into(), 4.into()));
            assert_ne!(r.id, 10, "the right half gets a fresh id");
        }
        _ => panic!("expected two clips"),
    }
}

#[test]
fn split_all_splits_every_clip_track_in_one_batch_and_undoes() {
    let mut p = two_track_fixture();
    let before = p.timeline.tracks.clone();
    let mut h = History::default();
    let batch = split_all(&p, 1.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let right_ids: Vec<u32> = p
        .timeline
        .tracks
        .iter()
        .enumerate()
        .filter_map(|(ti, track)| match &track.segments[..] {
            [Segment::Clip(left), Segment::Clip(right)] => {
                assert_eq!(left.id, [1, 10][ti], "the left half keeps its id");
                Some(right.id)
            }
            _ => None,
        })
        .collect();
    assert_eq!(p.timeline.tracks[0].segments.len(), 2, "video split");
    assert_eq!(p.timeline.tracks[1].segments.len(), 2, "audio split");
    assert_eq!(right_ids.len(), 2, "both right halves have ids");
    assert_ne!(right_ids[0], right_ids[1], "right ids are unique");
    assert_eq!(h.depth(), 1, "one undo entry for both tracks");

    h.undo(&mut p).unwrap();
    assert_eq!(p.timeline.tracks, before, "one undo restores both tracks");
}

#[test]
fn split_all_skips_non_clip_tracks_and_refuses_when_none_split() {
    // Playhead in the fixture's gap or on an edge cuts nothing.
    assert!(matches!(split_all(&fixture(), 2.5), Err(EditError::NoClip)));
    assert!(matches!(split_all(&fixture(), 0.0), Err(EditError::NoClip)));

    // A gap on the base track is left alone while a clip on audio splits.
    let mut p = fixture();
    let a = p.media[0].id;
    let ai = p.timeline.add_track(TrackKind::Audio);
    p.timeline.track_mut(ai).unwrap().segments = vec![crate::testing::clip(10, a, 0, 5)];
    let base_before = p.timeline.tracks[0].segments.clone();
    let mut h = History::default();
    let batch = split_all(&p, 2.5).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(
        p.timeline.tracks[0].segments, base_before,
        "the gap track is untouched"
    );
    assert_eq!(
        p.timeline.tracks[ai].segments.len(),
        2,
        "the audio clip split"
    );
}

#[test]
fn ops_reject_a_missing_track() {
    let p = two_track_fixture();
    assert!(matches!(
        trim_in_on(&p, 9, 1.0),
        Err(EditError::TrackNotFound(9))
    ));
    assert!(matches!(
        split_on(&p, 9, 1.0),
        Err(EditError::TrackNotFound(9))
    ));
    assert!(matches!(
        delete_under_on(&p, 9, 0.0),
        Err(EditError::TrackNotFound(9))
    ));
    assert!(matches!(
        add_transition_on(
            &p,
            9,
            1.0,
            TransitionKind::Dissolve,
            Seconds::from_integer(1)
        ),
        Err(EditError::TrackNotFound(9))
    ));
    assert!(matches!(
        transition_at_on(&p, 9, 1.0),
        Err(EditError::TrackNotFound(9))
    ));
}

#[test]
fn transition_ops_take_explicit_tracks_and_plain_names_wrap_the_first_video_track() {
    let mut p = clip_pair(); // two-clip video track at index 0
    let mut tracks = p.timeline.tracks.clone();
    tracks.insert(0, Track::new(TrackKind::Audio));
    p.timeline.tracks = tracks; // audio at 0, first video at 1
    p.validate().expect("the reordered fixture is valid");

    // An explicit track addresses that track and still refuses audio.
    assert!(matches!(
        add_transition_on(
            &p,
            0,
            3.0,
            TransitionKind::Dissolve,
            Seconds::from_integer(1)
        ),
        Err(EditError::TransitionsNeedVideo)
    ));
    let explicit = add_transition_on(
        &p,
        1,
        3.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    assert!(explicit.ops.iter().all(|op| matches!(
        op,
        EditOp::Insert { track: 1, .. }
            | EditOp::Remove { track: 1, .. }
            | EditOp::Replace { track: 1, .. }
    )));

    // Plain names wrap the first video track (index 1), not index 0.
    let plain =
        add_transition(&p, 3.0, TransitionKind::Dissolve, Seconds::from_integer(1)).unwrap();
    assert!(plain.ops.iter().all(|op| matches!(
        op,
        EditOp::Insert { track: 1, .. }
            | EditOp::Remove { track: 1, .. }
            | EditOp::Replace { track: 1, .. }
    )));
    let mut q = p.clone();
    History::default().apply(&mut q, plain, 0).unwrap();
    let (_, tr, start) = transition_at(&q, 3.0)
        .unwrap()
        .expect("the plain query finds the first video track's blend");
    assert_eq!(start, Seconds::from_integer(2));
    assert_eq!(tr.dur, Seconds::from_integer(1));
    assert!(transition_at_on(&q, 1, 3.0).unwrap().is_some());
}

#[test]
fn absurd_lengths_are_refused_not_wrapped() {
    let p = fixture();
    // A gap of i64::MAX frames overflowed the duration sum and wrapped
    // the track's length negative (and would panic in a debug build).
    assert!(matches!(
        insert_gap(&p, 1.0, i64::MAX),
        Err(EditError::TooLong(_))
    ));
    // A position beyond the limit never reaches the arithmetic at all.
    assert!(matches!(
        insert_gap(&p, 1e18, 30),
        Err(EditError::TooLong(_))
    ));
    assert!(matches!(split(&p, 1e18), Err(EditError::TooLong(_))));
    // The limit is the limit: a long-but-sane gap still works.
    assert!(insert_gap(&p, 1.0, 30).is_ok());
}

#[test]
fn validate_refuses_a_track_longer_than_the_limit() {
    let mut p = fixture();
    p.timeline
        .video_track_mut()
        .unwrap()
        .segments
        .push(Segment::Gap(Gap {
            duration: Seconds::from_integer(MAX_TIMELINE_SECONDS + 1),
        }));
    assert!(matches!(
        p.validate(),
        Err(ProjectError::Timeline(TimelineError::TooLong { .. }))
    ));
}

#[test]
fn a_slow_down_past_the_timeline_limit_is_refused() {
    let p = fixture(); // clip #1 is 2 s of source
    // 2 s at 0.000001× is ~23 days: past the limit, and it used to be
    // reported as "timeline corrupt" after the fact.
    assert!(matches!(
        set_speed(&p, 1, Seconds::new(1, 1_000_000)),
        Err(EditError::TooLong(_))
    ));
    // A sane slow-down still works.
    assert!(set_speed(&p, 1, Seconds::new(1, 10)).is_ok());
}

#[test]
fn error_messages_name_the_actual_problem() {
    let p = fixture(); // [Clip 0..2] [Gap 2..3] [Clip 3..5]
    // Splitting a gap is impossible — and the message must not claim
    // the playhead is "not in a gap" when it is.
    assert!(matches!(split(&p, 2.5), Err(EditError::NoClip)));
    // A position past the end is not an "empty timeline".
    let msg = split(&p, 99.0).unwrap_err().to_string();
    assert!(msg.contains("outside it"), "{msg}");
}

#[test]
fn split_all_skips_transitions_text_empty_and_sub_frame_tracks() {
    use crate::timeline::TextStyle;
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), crate::testing::probe_report("10"))
        .expect("asset");
    // Base: a clip pair with a 1 s dissolve at the 2.0 cut; playhead 1.5 is
    // inside the transition segment.
    p.timeline.video_track_mut().unwrap().segments = vec![
        crate::testing::clip(1, a, 0, 2),
        crate::testing::clip(2, a, 0, 2),
    ];
    let batch = add_transition_on(
        &p,
        0,
        2.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .expect("a dissolve");
    History::default().apply(&mut p, batch, 0).unwrap();
    // Text over the playhead.
    let ti = p.timeline.add_track(TrackKind::Video);
    p.timeline.track_mut(ti).unwrap().segments =
        vec![Segment::Text(crate::timeline::TextSegment {
            id: 5,
            duration: Seconds::from_integer(3),
            text: "title".into(),
            style: TextStyle::default(),
        })];
    // Empty track.
    p.timeline.add_track(TrackKind::Video);
    // Sub-frame side: 0.05 s is 1.5 frames at 30 fps, so splitting at one
    // frame leaves a half-frame tail that must be skipped.
    let sub = p.timeline.add_track(TrackKind::Video);
    p.timeline.track_mut(sub).unwrap().segments = vec![crate::testing::clip_at(
        6,
        a,
        Seconds::from_integer(0),
        Seconds::new(1, 20),
    )];
    // One splittable audio clip.
    let ai = p.timeline.add_track(TrackKind::Audio);
    p.timeline.track_mut(ai).unwrap().segments = vec![crate::testing::clip(10, a, 0, 3)];
    let transition_before = p.timeline.tracks[0].segments.clone();
    let text_before = p.timeline.tracks[ti].segments.clone();
    let sub_before = p.timeline.tracks[sub].segments.clone();
    let batch = split_all(&p, 1.5).expect("the audio clip splits");
    // With only the sub-frame clip under the playhead, the cut is skipped
    // and nothing else is left to split.
    let mut q = p.clone();
    q.timeline.tracks[0].segments.clear();
    q.timeline.tracks[ti].segments.clear();
    q.timeline.tracks[ai].segments.clear();
    assert!(matches!(split_all(&q, 1.0 / 30.0), Err(EditError::NoClip)));
    let mut probe = p.clone();
    for op in &batch.ops {
        op.apply(&mut probe).unwrap();
    }
    assert_eq!(probe.timeline.tracks[0].segments, transition_before);
    assert_eq!(probe.timeline.tracks[ti].segments, text_before);
    assert_eq!(probe.timeline.tracks[sub].segments, sub_before);
    assert_eq!(probe.timeline.tracks[ai].segments.len(), 2);
}

#[test]
fn split_all_on_a_rate_less_sequence_refuses_no_fps() {
    let mut p = Project::new();
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), crate::testing::probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![crate::testing::clip(1, a, 0, 2)];
    assert!(matches!(split_all(&p, 1.0), Err(EditError::NoFps)));
}
