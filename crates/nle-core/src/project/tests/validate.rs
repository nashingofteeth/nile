use super::*;

#[test]
fn duplicate_asset_ids_are_refused() {
    // The pool is addressed by id (`next_asset_id`, `remove_asset`), so two
    // assets sharing one id make `--asset` ambiguous. `validate` must refuse
    // both a save and a hand-edited load.
    let mut p = sample_project();
    p.media.push(p.media[0].clone());
    assert!(matches!(
        p.validate(),
        Err(ProjectError::AssetDuplicate(id)) if id == 1
    ));
    let loaded: Project = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    assert!(matches!(
        loaded.validate(),
        Err(ProjectError::AssetDuplicate(1))
    ));
}

#[test]
fn validate_rejects_missing_asset_refs() {
    let mut p = sample_project();
    if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        c.asset = 99;
    }
    assert!(matches!(p.validate(), Err(ProjectError::Asset(99, _))));
}

#[test]
fn a_clip_must_carry_the_tracks_kind_of_stream() {
    let audio_only = || {
        crate::testing::Probe::new()
            .duration("10")
            .audio_only()
            .format("m4a")
            .build()
    };
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/music.m4a".into(), audio_only())
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
        1,
        a,
        Seconds::from_integer(0),
        Seconds::from_integer(1),
    ))];
    // An audio-only file on a video track can't be exported at all.
    assert!(
        matches!(p.validate(), Err(ProjectError::Asset(1, msg)) if msg.contains("no video stream")),
        "{:?}",
        p.validate()
    );

    // And the reverse: a video-only file on an audio track.
    let video_only = probe_report("10", 320, 240, "30/1", false);
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/silent.mp4".into(), video_only)
        .expect("asset");
    let ai = p.timeline.add_track(TrackKind::Audio);
    p.timeline.track_mut(ai).unwrap().segments = vec![Segment::Clip(Clip::new(
        1,
        a,
        Seconds::from_integer(0),
        Seconds::from_integer(1),
    ))];
    assert!(
        matches!(p.validate(), Err(ProjectError::Asset(1, msg)) if msg.contains("no audio stream")),
        "{:?}",
        p.validate()
    );

    // A probe with no stream info is "unknown", not "absent".
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/unknown.mp4".into(), RawProbe::default())
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
        1,
        a,
        Seconds::from_integer(0),
        Seconds::from_integer(1),
    ))];
    assert!(p.validate().is_ok(), "{:?}", p.validate());
}

#[test]
fn audio_fades_must_be_non_negative() {
    let mut p = sample_project();
    p.audio.fade_in = Seconds::from_integer(-1);
    assert!(matches!(
        p.validate(),
        Err(ProjectError::SequenceAudio(1, ref why)) if why.contains("non-negative")
    ));
    p.audio = AudioSettings {
        normalize: true,
        fade_in: Seconds::new(1, 2),
        fade_out: Seconds::new(1, 4),
    };
    assert!(p.validate().is_ok(), "{:?}", p.validate());
    assert!(p.audio.is_active());
    assert!(p.audio.summary().contains("normalize on"));
}

#[test]
fn validate_rejects_broken_sequence_lists() {
    let mut p = Project::new();
    p.sequences.clear();
    assert!(matches!(p.validate(), Err(ProjectError::NoSequences)));

    let mut p = Project::new();
    p.sequences.push(p.sequences[0].clone());
    assert!(matches!(
        p.validate(),
        Err(ProjectError::SequenceDuplicate(1))
    ));

    let mut p = Project::new();
    p.active = 99;
    assert!(matches!(
        p.validate(),
        Err(ProjectError::SequenceNotFound(99))
    ));
}

#[test]
fn validate_rejects_a_segment_id_shared_across_tracks() {
    // Ids are sequence-wide (`next_clip_id` spans every track), so the
    // same id on two tracks would make `--clip` ambiguous.
    let mut p = sample_project();
    p.timeline.tracks.push(audio_track_clip(1));
    assert!(matches!(
        p.validate(),
        Err(ProjectError::SegmentDuplicate(1, 1))
    ));
}

#[test]
fn validate_reports_id_exhausted_before_a_segment_duplicate_at_the_ceiling() {
    // The reserved ceiling is refused before the duplicate set sees it,
    // even when two tracks share it. Moving the duplicate insert above
    // `id_has_room` would report `SegmentDuplicate` instead.
    let mut p = sample_project();
    if let Segment::Clip(clip) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        clip.id = u32::MAX;
    }
    p.timeline.tracks.push(audio_track_clip(u32::MAX));
    assert!(matches!(
        p.validate(),
        Err(ProjectError::IdExhausted("clip", u32::MAX))
    ));
}

#[test]
fn validate_rejects_a_clip_and_transition_sharing_an_id() {
    // Clips and transitions share one id space.
    let mut p = sample_project();
    p.timeline
        .video_track_mut()
        .unwrap()
        .segments
        .push(Segment::Transition(Transition {
            id: 1,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Clip {
                asset: 1,
                src_in: Seconds::from_integer(0),
                src_out: Seconds::from_integer(1),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Black,
        }));
    assert!(matches!(
        p.validate(),
        Err(ProjectError::SegmentDuplicate(1, 1))
    ));
}

#[test]
fn validate_accepts_unique_segment_ids_across_tracks() {
    let mut p = sample_project();
    p.timeline.tracks.push(audio_track_clip(3));
    assert!(p.validate().is_ok(), "{:?}", p.validate());
}

/// A valid trailing fade on a track whose only clip ends at 1 s: side `a`
/// matches the clip, side `b` is black at the timeline edge.
fn fade_after_clip(id: u32, asset: u32) -> Segment {
    Segment::Transition(Transition {
        id,
        dur: Seconds::from_integer(1),
        kind: TransitionKind::Dissolve,
        a: TransitionSource::Clip {
            asset,
            src_in: Seconds::from_integer(1),
            src_out: Seconds::from_integer(2),
            effects: Vec::new(),
            owner: None,
        },
        b: TransitionSource::Black,
    })
}

#[test]
fn validate_rejects_a_clip_and_transition_sharing_an_id_across_tracks() {
    let mut p = sample_project();
    let asset = p.media[0].id;
    p.timeline.tracks[0].segments = vec![Segment::Clip(Clip::new(
        1,
        asset,
        Seconds::from_integer(0),
        Seconds::from_integer(1),
    ))];
    p.timeline.tracks.push(Track::with_segments(
        TrackKind::Video,
        vec![
            Segment::Clip(Clip::new(
                5,
                asset,
                Seconds::from_integer(0),
                Seconds::from_integer(1),
            )),
            fade_after_clip(1, asset),
        ],
    ));
    assert!(matches!(
        p.validate(),
        Err(ProjectError::SegmentDuplicate(1, 1))
    ));

    // Unique ids satisfy validation and the full edit invariants: only the
    // cross-track clip/transition collision is refused.
    if let Segment::Transition(tr) = &mut p.timeline.tracks[1].segments[1] {
        tr.id = 6;
    }
    assert!(p.validate().is_ok(), "{:?}", p.validate());
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
}

#[test]
fn validate_rejects_a_transition_id_shared_across_tracks() {
    let mut p = sample_project();
    let asset = p.media[0].id;
    let clip = |id| {
        Segment::Clip(Clip::new(
            id,
            asset,
            Seconds::from_integer(0),
            Seconds::from_integer(1),
        ))
    };
    p.timeline.tracks[0].segments = vec![clip(1), fade_after_clip(2, asset)];
    p.timeline.tracks.push(Track::with_segments(
        TrackKind::Video,
        vec![clip(3), fade_after_clip(2, asset)],
    ));
    assert!(matches!(
        p.validate(),
        Err(ProjectError::SegmentDuplicate(1, 2))
    ));

    if let Segment::Transition(tr) = &mut p.timeline.tracks[1].segments[1] {
        tr.id = 4;
    }
    assert!(p.validate().is_ok(), "{:?}", p.validate());
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
}

#[test]
fn validate_refuses_a_negative_playhead() {
    // The stored playhead serializes as a rational string that `parse_rate`
    // only reads when non-negative, so a raw `Project::save` of a negative
    // cursor wrote a file `load` then rejected. Refuse it before writing.
    let mut p = Project::new();
    p.playhead = Seconds::from_integer(-5);
    assert!(matches!(
        p.validate(),
        Err(ProjectError::NegativePlayhead(1))
    ));
    assert!(matches!(
        p.validate(),
        Err(ProjectError::NegativePlayhead(1))
    ));
}

#[test]
fn validate_rejects_a_non_positive_frame_rate() {
    for rate in [Seconds::from_integer(0), Seconds::from_integer(-30)] {
        let mut p = Project::new();
        p.fps = Some(rate);
        assert!(
            matches!(p.validate(), Err(ProjectError::NonPositiveFps(1))),
            "{rate:?} must be refused"
        );
    }
}

#[test]
fn validate_rejects_a_frame_rate_above_the_timeline_grid() {
    let mut p = Project::new();
    p.fps = Some(Seconds::new(5_000_000_000_000_000_000, 1));
    assert!(
        matches!(p.validate(), Err(ProjectError::FpsTooLarge(1))),
        "{:?}",
        p.validate()
    );
    // The ceiling itself is accepted: a 24-hour timeline at i64::MAX/86400
    // fps still has a representable frame count.
    p.fps = Some(Seconds::new(
        i64::MAX,
        crate::timeline::MAX_TIMELINE_SECONDS,
    ));
    assert!(p.validate().is_ok(), "{:?}", p.validate());
}

#[test]
fn adding_a_sequence_with_an_absurd_frame_rate_is_refused() {
    let mut p = Project::new();
    assert!(matches!(
        p.add_sequence(
            "absurd",
            Some(Seconds::new(5_000_000_000_000_000_000, 1)),
            None
        ),
        Err(ProjectError::FpsTooLarge(2))
    ));
}

#[test]
fn load_rejects_a_zero_frame_rate_without_panicking() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(0));
    let loaded: Project = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    assert!(matches!(
        loaded.validate(),
        Err(ProjectError::NonPositiveFps(1))
    ));
}

#[test]
fn validate_rejects_a_transition_on_a_missing_asset() {
    // A transition owns its spans, so a hand-edited/corrupt reference to an
    // unpooled asset must be refused like a clip's (`remove_asset` cannot
    // strand one).
    let mut p = sample_project();
    p.timeline
        .video_track_mut()
        .unwrap()
        .segments
        .push(Segment::Transition(Transition {
            id: 99,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Clip {
                asset: 999,
                src_in: Seconds::from_integer(0),
                src_out: Seconds::from_integer(1),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Black,
        }));
    assert!(matches!(
        p.validate(),
        Err(ProjectError::Asset(999, ref why)) if why.contains("media pool")
    ));
}

#[test]
fn validate_rejects_a_transition_side_without_picture() {
    // A transition is rendered with xfade, which reads `[input:v]`; an
    // audio-only side would only fail inside ffmpeg. The clip rule
    // (`wrong_kind`) applies to transition sides too.
    let mut p = sample_project();
    let (music, _) = p
        .add_asset(
            "/media/music.m4a".into(),
            crate::testing::Probe::new()
                .duration("10")
                .audio_only()
                .format("m4a")
                .build(),
        )
        .expect("asset");
    p.timeline
        .video_track_mut()
        .unwrap()
        .segments
        .push(Segment::Transition(Transition {
            id: 99,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Clip {
                asset: music,
                src_in: Seconds::from_integer(0),
                src_out: Seconds::from_integer(1),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Black,
        }));
    assert!(
        matches!(p.validate(), Err(ProjectError::Asset(id, ref why)) if id == music && why.contains("no video stream") && why.contains("transition side")),
        "{:?}",
        p.validate()
    );
}

#[test]
fn source_bounds_refuse_a_transition_side_past_media() {
    let mut p = sample_project();
    let asset = p.media[0].id;
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Transition(Transition {
        id: 9,
        dur: Seconds::from_integer(1),
        kind: TransitionKind::Dissolve,
        a: TransitionSource::Clip {
            asset,
            src_in: Seconds::from_integer(0),
            src_out: Seconds::from_integer(999),
            effects: Vec::new(),
            owner: None,
        },
        b: TransitionSource::Black,
    })];
    assert!(matches!(
        p.check_source_bounds(),
        Err(ProjectError::Asset(id, msg)) if id == asset && msg.contains("transition #9")
    ));
}

#[test]
fn validate_checks_full_fade_owner_identity() {
    let base = sample_project();
    let asset = base.media[0].id;
    let with_owner = |owner: Option<u32>| {
        let mut p = base.clone();
        p.timeline.video_track_mut().unwrap().segments = vec![Segment::Transition(Transition {
            id: 2,
            dur: Seconds::from_integer(2),
            kind: TransitionKind::FadeBlack,
            a: TransitionSource::Clip {
                asset,
                src_in: Seconds::from_integer(0),
                src_out: Seconds::from_integer(2),
                effects: Vec::new(),
                owner,
            },
            b: TransitionSource::Black,
        })];
        p
    };

    assert!(
        matches!(
            with_owner(None).validate(),
            Err(ProjectError::Timeline(TimelineError::Corrupt(ref msg)))
                if msg.contains("missing the consumed clip id")
        ),
        "a full-fade span must carry its owner"
    );
    assert!(matches!(
        with_owner(Some(0)).validate(),
        Err(ProjectError::IdZero("clip"))
    ));
    assert!(matches!(
        with_owner(Some(u32::MAX)).validate(),
        Err(ProjectError::IdExhausted("clip", u32::MAX))
    ));
    assert!(matches!(
        with_owner(Some(2)).validate(),
        Err(ProjectError::SegmentDuplicate(1, 2))
    ));
    assert!(
        with_owner(Some(9)).validate().is_ok(),
        "a unique owner id is valid"
    );
    assert_eq!(
        with_owner(Some(9)).next_clip_id().unwrap(),
        10,
        "the allocator retires the owner id while the span lives"
    );

    let mut ordinary = base;
    ordinary.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip::new(
            1,
            asset,
            Seconds::from_integer(0),
            Seconds::from_integer(2),
        )),
        Segment::Transition(Transition {
            id: 2,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Clip {
                asset,
                src_in: Seconds::from_integer(1),
                src_out: Seconds::from_integer(2),
                effects: Vec::new(),
                owner: Some(9),
            },
            b: TransitionSource::Clip {
                asset,
                src_in: Seconds::from_integer(2),
                src_out: Seconds::from_integer(3),
                effects: Vec::new(),
                owner: None,
            },
        }),
    ];
    assert!(
        matches!(
            ordinary.validate(),
            Err(ProjectError::Timeline(TimelineError::Corrupt(ref msg)))
                if msg.contains("only a full-fade span may own")
        ),
        "a clip-to-clip blend side must not claim an owner: {:?}",
        ordinary.validate()
    );
}

#[test]
fn duplicate_effect_kinds_are_refused_on_load_validation() {
    use crate::timeline::{AdjustmentSegment, Effect};

    let mut p = sample_project();
    if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        c.effects = vec![Effect::eq(0.1, 1.0, 1.0), Effect::eq(0.2, 1.0, 1.0)];
    }
    let err = p.validate().expect_err("duplicate clip effects");
    assert!(err.to_string().contains("duplicate eq effect"), "{err}");

    let mut p = sample_project();
    p.timeline
        .video_track_mut()
        .unwrap()
        .segments
        .push(Segment::Adjustment(AdjustmentSegment {
            id: 9,
            duration: Seconds::from_integer(1),
            effects: vec![Effect::eq(0.1, 1.0, 1.0), Effect::eq(0.2, 1.0, 1.0)],
        }));
    let err = p.validate().expect_err("duplicate adjustment effects");
    assert!(err.to_string().contains("duplicate eq effect"), "{err}");

    let mut p = sample_project();
    p.timeline
        .video_track_mut()
        .unwrap()
        .segments
        .push(Segment::Transition(Transition {
            id: 9,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Clip {
                asset: 1,
                src_in: Seconds::from_integer(0),
                src_out: Seconds::from_integer(1),
                effects: vec![Effect::eq(0.1, 1.0, 1.0), Effect::eq(0.2, 1.0, 1.0)],
                owner: None,
            },
            b: TransitionSource::Black,
        }));
    let err = p.validate().expect_err("duplicate transition side effects");
    assert!(err.to_string().contains("duplicate eq effect"), "{err}");
}
