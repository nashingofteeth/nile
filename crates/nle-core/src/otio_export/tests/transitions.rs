use super::*;

fn dissolve_project(frames: i64, kind: TransitionKind) -> Project {
    let mut p = Project::new();
    p.fps = Some(seconds(30));
    let (asset, _) = p
        .add_asset("/media/blend.mp4".into(), probe_report("10"))
        .expect("asset");
    let dur = Seconds::new(frames, 30);
    let left = Clip::new(1, asset, seconds(0), seconds(2));
    let right = Clip::new(3, asset, seconds(5), seconds(7));
    let transition = Transition {
        id: 2,
        dur,
        kind,
        a: TransitionSource::Clip {
            asset,
            src_in: seconds(2),
            src_out: seconds(2) + dur,
            effects: Vec::new(),
            owner: None,
        },
        b: TransitionSource::Clip {
            asset,
            src_in: seconds(5) - dur,
            src_out: seconds(5),
            effects: Vec::new(),
            owner: None,
        },
    };
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(left),
        Segment::Transition(transition),
        Segment::Clip(right),
    ];
    p
}

#[test]
fn dissolve_maps_to_standard_transition_with_odd_and_even_splits() {
    for frames in [30, 15] {
        let p = dissolve_project(frames, TransitionKind::Dissolve);
        let options = OtioExportOptions::default();
        let out = export(&p, 1, Path::new("/"), &options).expect("export");
        assert!(out.lossy.is_empty(), "{:?}", out.lossy);
        let doc: Value = serde_json::from_str(&out.json).unwrap();
        let children = doc["tracks"]["children"][0]["children"]
            .as_array()
            .expect("track children");
        assert_eq!(children.len(), 3, "clip, transition, clip");
        assert_eq!(children[0]["OTIO_SCHEMA"], "Clip.2");
        assert_eq!(children[1]["OTIO_SCHEMA"], "Transition.1");
        assert_eq!(children[2]["OTIO_SCHEMA"], "Clip.2");
        assert_eq!(children[1]["transition_type"], "SMPTE_Dissolve");
        let in_frames = frames / 2;
        let out_frames = frames - in_frames;
        assert_eq!(children[1]["in_offset"]["rate"], 30.0);
        assert_eq!(children[1]["out_offset"]["rate"], 30.0);
        assert_eq!(children[1]["in_offset"]["value"], in_frames);
        assert_eq!(children[1]["out_offset"]["value"], out_frames);
        // Visible 2 s clips; the left grows by in and the right starts back
        // by out so the timeline is still 2 s + transition + 2 s and the
        // Resolve transition spans [2 s, 2 s + transition].
        assert_eq!(children[0]["source_range"]["start_time"]["value"], 0);
        assert_eq!(
            children[0]["source_range"]["duration"]["value"],
            60 + in_frames
        );
        assert_eq!(
            children[2]["source_range"]["start_time"]["value"],
            150 - out_frames
        );
        assert_eq!(
            children[2]["source_range"]["duration"]["value"],
            60 + out_frames
        );
        assert_eq!(
            children[0]["source_range"]["duration"]["value"]
                .as_i64()
                .unwrap()
                + children[2]["source_range"]["duration"]["value"]
                    .as_i64()
                    .unwrap(),
            120 + frames,
            "track duration is unchanged by the mapping"
        );
        let strict = export(&p, 1, Path::new("/"), &OtioExportOptions { strict: true }).unwrap();
        assert_eq!(strict.json, out.json, "strict accepts a mapped dissolve");
    }
}

#[test]
fn dissolve_on_both_ends_extends_both_sides_of_the_middle_clip() {
    let mut p = Project::new();
    p.fps = Some(seconds(30));
    let (asset, _) = p
        .add_asset("/media/blend.mp4".into(), probe_report("20"))
        .expect("asset");
    let dur = seconds(1);
    let transition = |id, a_in, b_in| Transition {
        id,
        dur,
        kind: TransitionKind::Dissolve,
        a: TransitionSource::Clip {
            asset,
            src_in: a_in,
            src_out: a_in + dur,
            effects: Vec::new(),
            owner: None,
        },
        b: TransitionSource::Clip {
            asset,
            src_in: b_in,
            src_out: b_in + dur,
            effects: Vec::new(),
            owner: None,
        },
    };
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip::new(1, asset, seconds(0), seconds(2))),
        Segment::Transition(transition(2, seconds(2), seconds(4))),
        Segment::Clip(Clip::new(3, asset, seconds(5), seconds(7))),
        Segment::Transition(transition(4, seconds(7), seconds(9))),
        Segment::Clip(Clip::new(5, asset, seconds(10), seconds(12))),
    ];
    let out = export(&p, 1, Path::new("/"), &OtioExportOptions::default()).expect("export");
    assert!(out.lossy.is_empty(), "{:?}", out.lossy);
    let doc: Value = serde_json::from_str(&out.json).unwrap();
    let children = doc["tracks"]["children"][0]["children"]
        .as_array()
        .expect("track children");
    assert_eq!(children.len(), 5);
    assert_eq!(children[0]["OTIO_SCHEMA"], "Clip.2");
    assert_eq!(children[1]["OTIO_SCHEMA"], "Transition.1");
    assert_eq!(children[2]["OTIO_SCHEMA"], "Clip.2");
    assert_eq!(children[3]["OTIO_SCHEMA"], "Transition.1");
    assert_eq!(children[4]["OTIO_SCHEMA"], "Clip.2");
    assert_eq!(children[0]["source_range"]["duration"]["value"], 75);
    assert_eq!(children[2]["source_range"]["start_time"]["value"], 135);
    assert_eq!(children[2]["source_range"]["duration"]["value"], 90);
    assert_eq!(children[4]["source_range"]["start_time"]["value"], 285);
    assert_eq!(children[4]["source_range"]["duration"]["value"], 75);
    assert_eq!(
        children
            .iter()
            .filter_map(|c| c["source_range"]["duration"]["value"].as_i64())
            .sum::<i64>(),
        240,
        "2 s + 1 s + 2 s + 1 s + 2 s stays 8 s"
    );
    let parsed = crate::otio::parse(&out.json).expect("parse both-ends export");
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    let built = crate::otio::build(&parsed, &|path| {
        (path == Path::new("/media/blend.mp4")).then_some(1)
    })
    .expect("build both-ends");
    assert_eq!(built, p.timeline, "dissolves on both ends round-trip");
}

#[test]
fn non_dissolve_and_mismatched_transitions_stay_typed_lossy_gap_placeholders() {
    let mut mismatched = dissolve_project(30, TransitionKind::Dissolve);
    let Segment::Transition(tr) = &mut mismatched.timeline.video_track_mut().unwrap().segments[1]
    else {
        panic!("expected transition");
    };
    let TransitionSource::Clip {
        src_in, src_out, ..
    } = &mut tr.a
    else {
        panic!("expected clip side");
    };
    *src_in = seconds(2) + Seconds::new(1, 30);
    *src_out = *src_in + seconds(1);
    for p in [
        dissolve_project(30, TransitionKind::FadeBlack),
        dissolve_project(
            30,
            TransitionKind::Dip {
                color: crate::timeline::Rgb::WHITE,
            },
        ),
        mismatched,
    ] {
        let out = export(&p, 1, Path::new("/"), &OtioExportOptions::default()).expect("export");
        assert_eq!(
            out.lossy,
            vec![LossyFeature {
                track: Some(0),
                segment: Some(2),
                kind: LossyKind::Transition,
            }]
        );
        let doc: Value = serde_json::from_str(&out.json).unwrap();
        let children = doc["tracks"]["children"][0]["children"]
            .as_array()
            .expect("track children");
        assert_eq!(children.len(), 3, "clip, gap placeholder, clip");
        assert_eq!(children[1]["OTIO_SCHEMA"], "Gap.1");
        assert_eq!(children[1]["source_range"]["duration"]["value"], 30);
        assert_eq!(children[0]["source_range"]["duration"]["value"], 60);
        assert_eq!(children[2]["source_range"]["start_time"]["value"], 150);
        assert_eq!(children[2]["source_range"]["duration"]["value"], 60);
        let strict = export(&p, 1, Path::new("/"), &OtioExportOptions { strict: true })
            .expect_err("strict refuses an unmapped transition");
        assert_eq!(strict, OtioExportError::Lossy(out.lossy));
    }
}

#[test]
fn dissolve_on_durationless_media_available_range_covers_handles() {
    let mut p = Project::new();
    p.fps = Some(seconds(30));
    let (asset, _) = p
        .add_asset(
            "/media/still.png".into(),
            crate::testing::Probe::new().format("image2").build(),
        )
        .expect("still asset");
    assert_eq!(p.media[0].duration(), None, "still has no probed duration");
    let dur = Seconds::new(15, 30);
    let transition = Transition {
        id: 2,
        dur,
        kind: TransitionKind::Dissolve,
        a: TransitionSource::Clip {
            asset,
            src_in: seconds(2),
            src_out: seconds(2) + dur,
            effects: Vec::new(),
            owner: None,
        },
        b: TransitionSource::Clip {
            asset,
            src_in: seconds(5) - dur,
            src_out: seconds(5),
            effects: Vec::new(),
            owner: None,
        },
    };
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip::new(1, asset, seconds(0), seconds(2))),
        Segment::Transition(transition),
        Segment::Clip(Clip::new(3, asset, seconds(5), seconds(7))),
    ];
    let out = export(&p, 1, Path::new("/"), &OtioExportOptions::default()).expect("export");
    assert!(out.lossy.is_empty(), "{:?}", out.lossy);
    let doc: Value = serde_json::from_str(&out.json).unwrap();
    let children = doc["tracks"]["children"][0]["children"]
        .as_array()
        .expect("track children");
    for clip in [&children[0], &children[2]] {
        let start = clip["source_range"]["start_time"]["value"]
            .as_f64()
            .unwrap();
        let range = clip["source_range"]["duration"]["value"].as_f64().unwrap();
        let available =
            clip["media_references"]["DEFAULT_MEDIA"]["available_range"]["duration"]["value"]
                .as_f64()
                .unwrap();
        assert!(
            start >= 0.0 && start + range <= available,
            "source range {start}..{} must fit available {available}: {clip}",
            start + range
        );
    }
    assert_eq!(
        children[0]["media_references"]["DEFAULT_MEDIA"]["available_range"]["duration"]["value"],
        75,
        "available range exposes the rest of the outgoing transition side"
    );
}

#[test]
fn dissolve_with_negative_right_preroll_stays_lossy() {
    let mut p = dissolve_project(15, TransitionKind::Dissolve);
    let asset = p.media[0].id;
    let segments = &mut p.timeline.video_track_mut().unwrap().segments;
    let Segment::Transition(tr) = &mut segments[1] else {
        panic!("expected transition");
    };
    tr.b = TransitionSource::Clip {
        asset,
        src_in: Seconds::new(-1, 10),
        src_out: Seconds::new(2, 5),
        effects: Vec::new(),
        owner: None,
    };
    let Segment::Clip(right) = &mut segments[2] else {
        panic!("expected right clip");
    };
    right.asset_in = Seconds::new(2, 5);
    right.asset_out = Seconds::new(9, 10);
    let out = export(&p, 1, Path::new("/"), &OtioExportOptions::default()).expect("export");
    assert_eq!(
        out.lossy,
        vec![LossyFeature {
            track: Some(0),
            segment: Some(2),
            kind: LossyKind::Transition,
        }]
    );
    let doc: Value = serde_json::from_str(&out.json).unwrap();
    let children = doc["tracks"]["children"][0]["children"]
        .as_array()
        .expect("track children");
    assert_eq!(children[1]["OTIO_SCHEMA"], "Gap.1");
}

#[test]
fn exported_dissolve_round_trips_through_parse_and_build() {
    for frames in [30, 15] {
        let p = dissolve_project(frames, TransitionKind::Dissolve);
        let out = export(&p, 1, Path::new("/"), &OtioExportOptions::default()).expect("export");
        let parsed = crate::otio::parse(&out.json).expect("parse exported dissolve");
        assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
        assert!(matches!(
            parsed.tracks[0].items[1],
            crate::otio::OtioItem::Transition(_)
        ));
        let built = crate::otio::build(&parsed, &|path| {
            (path == Path::new("/media/blend.mp4")).then_some(1)
        })
        .expect("build dissolve");
        assert_eq!(
            built, p.timeline,
            "dissolve round-trips for {frames} frames"
        );
    }
    // A non-zero embedded media timecode shifts both ranges together; the
    // importer normalizes the origin before checking dissolve handles.
    let p = dissolve_project(15, TransitionKind::Dissolve);
    let mut origins = MediaOrigins::new();
    origins.insert(1, seconds(3600));
    let out = export_with_origins(
        &p,
        1,
        Path::new("/"),
        &OtioExportOptions::default(),
        &origins,
    )
    .expect("export timecoded dissolve");
    let doc: Value = serde_json::from_str(&out.json).unwrap();
    let children = doc["tracks"]["children"][0]["children"].as_array().unwrap();
    assert_eq!(children[0]["source_range"]["start_time"]["value"], 108_000);
    assert_eq!(
        children[2]["source_range"]["start_time"]["value"],
        108_000 + 150 - 8,
        "the 15-frame dissolve's right side pre-rolls 8 frames"
    );
    assert_eq!(
        children[0]["media_references"]["DEFAULT_MEDIA"]["available_range"]["start_time"]["value"],
        108_000
    );
    let parsed = crate::otio::parse(&out.json).expect("parse timecoded dissolve");
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    let built = crate::otio::build(&parsed, &|path| {
        (path == Path::new("/media/blend.mp4")).then_some(1)
    })
    .expect("build timecoded dissolve");
    assert_eq!(built, p.timeline, "timecoded dissolve round-trips");
}
