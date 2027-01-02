use super::*;

#[test]
fn slicing_close_large_denominators_stays_valid() {
    let mut t = Timeline::new();
    let mut c = match clip(1, 2) {
        Segment::Clip(c) => c,
        _ => unreachable!(),
    };
    c.asset_in = Seconds::new(299, 15);
    c.asset_out = Seconds::from_integer(20);
    c.speed = Seconds::new(1, 1_000_000);
    t.tracks[0].segments.push(Segment::Clip(c));
    let sliced = t
        .slice_range(Seconds::new(57_273, 1000), Seconds::new(59_202, 1000))
        .unwrap();
    assert_eq!(sliced.end(), Seconds::new(1_929, 1000));
    sliced.validate().unwrap();
}

#[test]
fn slice_range_refuses_hostile_rationals_instead_of_panicking() {
    // A validated clip can map a half-second timeline offset past the exact
    // Rational64 grid: source_time used to expect() and panic in slicing.
    let d = 5_000_000_000_000_000_000i64;
    let mut t = Timeline::new();
    let mut c = match clip(1, 2) {
        Segment::Clip(c) => c,
        _ => unreachable!(),
    };
    c.asset_in = Seconds::new(1, d);
    c.asset_out = Seconds::new(2, d);
    c.speed = Seconds::new(1, d);
    t.tracks[0].segments.push(Segment::Clip(c));
    t.validate().expect("the hostile fixture passes validation");
    let sliced =
        std::panic::catch_unwind(|| t.slice_range(Seconds::new(1, 2), Seconds::from_integer(1)));
    assert!(sliced.is_ok(), "slice_range panicked instead of refusing");
    assert!(matches!(sliced.unwrap(), Err(TimelineError::Corrupt(_))));

    // Even computing the slice length can overflow the exact rational grid.
    let empty = Timeline::new();
    let start = Seconds::new(1, 3_500_000_011);
    let end = Seconds::new(1, 3_500_000_003);
    let refused = std::panic::catch_unwind(|| empty.slice_range(start, end));
    assert!(refused.is_ok(), "slice_range length panicked");
    assert!(matches!(refused.unwrap(), Err(TimelineError::Corrupt(_))));
}

#[test]
fn source_mapping_scales_by_speed() {
    // 2× clip reading source [1, 5): 1s of timeline = 2s of source.
    let c = Clip {
        id: 1,
        asset: 1,
        asset_in: Seconds::from_integer(1),
        asset_out: Seconds::from_integer(5),
        speed: Seconds::from_integer(2),
        effects: Vec::new(),
        link: None,
    };
    assert_eq!(
        c.source_at(Seconds::from_integer(1)),
        Seconds::from_integer(3)
    );
    assert_eq!(
        c.timeline_offset_of(Seconds::from_integer(3)),
        Seconds::from_integer(1)
    );
}

#[test]
fn end_is_the_sum_of_segments() {
    let t = Track {
        kind: TrackKind::Video,
        muted: false,
        sync: true,
        segments: vec![clip(1, 2), gap(1), clip(2, 3)],
    };
    assert_eq!(t.end(), Seconds::from_integer(6));
    assert_eq!(t.start_of(0), Seconds::from_integer(0));
    assert_eq!(t.start_of(1), Seconds::from_integer(2));
    assert_eq!(t.start_of(2), Seconds::from_integer(3));
    assert_eq!(t.start_of(3), Seconds::from_integer(6));
}

#[test]
fn index_at_and_clip_at() {
    let t = Track {
        kind: TrackKind::Video,
        muted: false,
        sync: true,
        segments: vec![clip(1, 2), gap(1), clip(2, 3)],
    };
    assert_eq!(t.index_at(Seconds::from_integer(0)), Some(0));
    assert_eq!(t.index_at(Seconds::from_integer(2)), Some(1), "gap start");
    assert_eq!(
        t.index_at(Seconds::from_integer(3)),
        Some(2),
        "the clip after the gap"
    );
    assert_eq!(
        t.index_at(Seconds::from_integer(6)),
        None,
        "the end belongs to no segment"
    );
    assert!(t.clip_at(Seconds::from_integer(4)).is_some());
    assert!(
        t.clip_at(Seconds::from_integer(2)).is_none(),
        "inside a gap"
    );
    assert_eq!(t.clip_index(2), Some(2));
    assert_eq!(t.clip_index(9), None);
}

#[test]
fn validate_rejects_bad_spans() {
    let mut p_timeline = Timeline::new();
    p_timeline.tracks[0].segments = vec![Segment::Clip(Clip {
        id: 1,
        asset: 1,
        asset_in: Seconds::from_integer(2),
        asset_out: Seconds::from_integer(2),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })];
    assert!(p_timeline.validate().is_err());
    p_timeline.tracks[0].segments = vec![gap(0)];
    assert!(p_timeline.validate().is_err());
}

#[test]
fn tracks_are_addressed_by_index_and_kind() {
    let mut t = Timeline::new();
    assert_eq!(t.tracks.len(), 1, "one video track to start");
    assert_eq!(t.video_tracks().count(), 1);
    assert_eq!(t.audio_tracks().count(), 0);
    assert_eq!(t.video_track().unwrap().kind, TrackKind::Video);
    assert!(t.track(1).is_none());

    let ai = t.add_track(TrackKind::Audio);
    assert_eq!(ai, 1, "add_track returns the new index");
    assert_eq!(t.track(1).unwrap().kind, TrackKind::Audio);
    assert_eq!(t.video_tracks().count(), 1);
    assert_eq!(t.audio_tracks().count(), 1);
    // video_track() is the *first* video, not the last track.
    assert_eq!(t.video_track().unwrap().kind, TrackKind::Video);
    t.track_mut(1).unwrap().muted = true;
    assert!(t.track(1).unwrap().muted);
}

#[test]
fn muted_defaults_false_and_round_trips() {
    let t = Track::new(TrackKind::Audio);
    assert!(!t.muted, "new tracks are not muted");
    // A track written before the field existed parses as unmuted.
    let legacy: Track = serde_json::from_str(r#"{"kind":"Video","segments":[]}"#).unwrap();
    assert!(!legacy.muted);
    // And it round-trips once set.
    let mut t = Track::new(TrackKind::Video);
    t.muted = true;
    let json = serde_json::to_string(&t).unwrap();
    let back: Track = serde_json::from_str(&json).unwrap();
    assert_eq!(t, back);
}

#[test]
fn validate_requires_a_video_track() {
    let no_video = Timeline {
        tracks: vec![Track::new(TrackKind::Audio)],
    };
    assert!(matches!(
        no_video.validate(),
        Err(TimelineError::NoVideoTrack)
    ));

    let mut ok = Timeline::new();
    ok.add_track(TrackKind::Audio);
    assert!(ok.validate().is_ok());
}

fn trans(dur: i64, a: TransitionSource) -> Segment {
    Segment::Transition(Transition {
        id: 1,
        dur: Seconds::from_integer(dur),
        kind: TransitionKind::Dissolve,
        a,
        b: TransitionSource::Black,
    })
}

#[test]
fn validate_rejects_bad_transitions() {
    let clip = |in_: i64, out: i64| TransitionSource::Clip {
        asset: 1,
        src_in: Seconds::from_integer(in_),
        src_out: Seconds::from_integer(out),
        effects: Vec::new(),
        owner: None,
    };
    let mut t = Timeline::new();

    t.tracks[0].segments = vec![trans(1, TransitionSource::Black)];
    assert!(t.validate().is_err(), "needs a clip side");

    t.tracks[0].segments = vec![trans(0, clip(0, 1))];
    assert!(t.validate().is_err(), "non-positive duration");

    t.tracks[0].segments = vec![trans(1, clip(2, 2))];
    assert!(t.validate().is_err(), "non-positive source span");

    t.tracks[0].segments = vec![trans(1, clip(0, 1))];
    assert!(t.validate().is_ok());

    // A transition on an audio track can't render (the exporter's graph
    // is video-only for it) — the loader refuses the hand-edited state
    // the edit paths already forbid.
    let mut t = Timeline::new();
    t.add_track(TrackKind::Audio);
    t.tracks[1].segments = vec![trans(1, clip(0, 1))];
    assert!(
        matches!(t.validate(), Err(TimelineError::Corrupt(ref m)) if m.contains("audio")),
        "{:?}",
        t.validate()
    );
}

#[test]
fn validate_rejects_text_on_an_audio_track() {
    let mut t = Timeline::new();
    t.add_track(TrackKind::Audio);
    t.tracks[1].segments = vec![Segment::Text(TextSegment {
        id: 3,
        duration: Seconds::from_integer(1),
        text: "Hi".into(),
        style: Default::default(),
    })];
    let refused = |t: &Timeline| {
        matches!(
            t.validate(),
            Err(TimelineError::Corrupt(ref m)) if m.contains("a text is on an audio track")
        )
    };
    assert!(refused(&t), "audio-track text: {:?}", t.validate());
    let loaded: Timeline = serde_json::from_str(&serde_json::to_string(&t).unwrap()).unwrap();
    assert!(refused(&loaded), "round-trip: {:?}", loaded.validate());
}

/// Hand-edited arithmetic that the rational can't hold is rejected, not a
/// panic: `validate` used to sum durations before checking them (a zero
/// `speed` divided by zero) and to add with the panicking operator.
#[test]
fn validate_rejects_arithmetic_it_cannot_hold() {
    let mut t = Timeline::new();
    let clip = |id, out: Seconds, speed: Seconds| {
        Segment::Clip(Clip {
            id,
            asset: 1,
            asset_in: Seconds::from_integer(0),
            asset_out: out,
            speed,
            effects: Vec::new(),
            link: None,
        })
    };
    let one = Seconds::from_integer(1);
    let zero = Seconds::from_integer(0);

    t.tracks[0].segments = vec![clip(1, Seconds::from_integer(3), zero)];
    assert!(
        matches!(t.validate(), Err(TimelineError::Corrupt(ref m)) if m.contains("speed")),
        "a zero speed is caught before the length sums"
    );

    // Two tiny slivers whose exact sum overflows the numerator.
    t.tracks[0].segments = vec![
        clip(1, Seconds::new(1, i64::MAX), one),
        clip(2, Seconds::new(1, i64::MAX - 1), one),
    ];
    assert!(
        matches!(t.validate(), Err(TimelineError::Corrupt(ref m)) if m.contains("overflows")),
        "an overflowing sum is corrupt, not a panic"
    );

    // A single duration that can't be represented at all.
    t.tracks[0].segments = vec![clip(1, Seconds::from_integer(3), Seconds::new(1, i64::MAX))];
    assert!(
        matches!(t.validate(), Err(TimelineError::Corrupt(ref m)) if m.contains("overflows")),
        "an overflowing duration is corrupt, not a panic"
    );
}

// One definition of the timeline↔source boundary: a retimed clip's two
// conversions are inverses, and the free functions are what both a `Clip`
// and a recorded `FrameSource` call.
#[test]
fn the_source_boundary_round_trips_at_a_retime() {
    let c = Clip {
        id: 1,
        asset: 1,
        asset_in: Seconds::from_integer(3),
        asset_out: Seconds::from_integer(5),
        speed: Seconds::from_integer(2),
        effects: Vec::new(),
        link: None,
    };
    let offset = Seconds::new(1, 2); // half a timeline second at 2×
    let source = c.source_at(offset);
    assert_eq!(source, Seconds::from_integer(4), "3 s + 0.5 s × 2");
    assert_eq!(c.timeline_offset_of(source), offset, "the inverse");
    assert_eq!(source_time(c.asset_in, c.speed, offset), source);
    assert_eq!(
        c.duration(),
        Seconds::from_integer(1),
        "2 s of source at 2×"
    );
}

#[test]
fn clip_position_returns_none_when_offsets_overflow() {
    let track = Track {
        kind: TrackKind::Video,
        muted: false,
        sync: true,
        segments: vec![gap(i64::MAX), clip(1, 2)],
    };
    assert_eq!(
        clip_position(&[track], 1, Seconds::from_integer(1)),
        None,
        "checked prefix + source offset must refuse instead of overflowing"
    );
}

#[test]
fn slice_range_rebases_keyed_clip_origins_like_a_trim_in() {
    let mut t = Timeline::new();
    let mut c = match clip(1, 4) {
        Segment::Clip(c) => c,
        _ => unreachable!(),
    };
    let key = |at: i64, x: f64, y: f64| {
        CropKey::of(
            Seconds::from_integer(at),
            x,
            y,
            80.0,
            80.0,
            crate::timeline::Ease::Linear,
        )
    };
    c.effects = vec![
        Effect::Crop {
            x: 0.0,
            y: 0.0,
            w: 80.0,
            h: 80.0,
            keys: vec![key(0, 0.0, 0.0), key(1, 10.0, 10.0), key(3, 10.0, 10.0)],
            origin: Seconds::from_integer(0),
        },
        Effect::Scale {
            w: 100.0,
            h: 100.0,
            keys: vec![ScaleKey::new(
                Seconds::from_integer(1),
                Ease::Linear,
                ScaleParams { w: 90.0, h: 90.0 },
            )],
            origin: Seconds::from_integer(0),
        },
        Effect::crop(10.0, 10.0, 80.0, 80.0),
    ];
    let original_crop = c.effects[0].at(Seconds::from_integer(1));
    t.tracks[0].segments = vec![Segment::Clip(c)];
    let sliced = t
        .slice_range(Seconds::from_integer(1), Seconds::from_integer(3))
        .expect("slice");
    let Segment::Clip(sliced_clip) = &sliced.tracks[0].segments[0] else {
        panic!("slice keeps the clip");
    };
    assert_eq!(sliced_clip.asset_in, Seconds::from_integer(1));
    assert_eq!(sliced_clip.asset_out, Seconds::from_integer(3));
    assert_eq!(sliced_clip.effects[0].origin(), Seconds::from_integer(1));
    assert_eq!(sliced_clip.effects[1].origin(), Seconds::from_integer(1));
    assert_eq!(sliced_clip.effects[2].origin(), Seconds::from_integer(0));
    assert_eq!(
        sliced_clip.effects[0].at(Seconds::from_integer(0)),
        original_crop,
        "slice head samples the original authored key at t=1"
    );
    assert_eq!(
        sliced_clip.effects[0].at(Seconds::from_integer(0)),
        Effect::Crop {
            x: 10.0,
            y: 10.0,
            w: 80.0,
            h: 80.0,
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        }
        .at(Seconds::from_integer(0)),
        "frame zero resolves the authored x=10 key"
    );
    // A tail cut leaves the authored line untouched.
    let tail = t
        .slice_range(Seconds::from_integer(0), Seconds::from_integer(2))
        .expect("tail slice");
    let Segment::Clip(tail_clip) = &tail.tracks[0].segments[0] else {
        panic!("tail keeps the clip");
    };
    assert_eq!(tail_clip.effects[0].origin(), Seconds::from_integer(0));
}
