use super::*;

/// A one-video-track timeline: clip, gap, clip. Rates agree (24 == 24),
/// so `speed = 1` and the source range is literal seconds.
const CUTS: &str = r#"{
      "OTIO_SCHEMA": "Timeline.1",
      "name": "cuts",
      "tracks": { "OTIO_SCHEMA": "Stack.1", "children": [
        { "OTIO_SCHEMA": "Track.1", "kind": "Video", "children": [
          { "OTIO_SCHEMA": "Clip.1", "name": "a.mp4",
            "source_range": {
              "OTIO_SCHEMA": "TimeRange.1",
              "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 48.0 },
              "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 48.0 } },
            "media_reference": { "OTIO_SCHEMA": "ExternalReference.1",
              "target_url": "/media/a.mp4",
              "available_range": {
                "OTIO_SCHEMA": "TimeRange.1",
                "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
                "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 240.0 } } } },
          { "OTIO_SCHEMA": "Gap.1",
            "source_range": {
              "OTIO_SCHEMA": "TimeRange.1",
              "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
              "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 24.0 } } },
          { "OTIO_SCHEMA": "Clip.1", "name": "b.mp4",
            "source_range": {
              "OTIO_SCHEMA": "TimeRange.1",
              "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 24.0 },
              "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 72.0 } },
            "media_reference": { "OTIO_SCHEMA": "ExternalReference.1",
              "target_url": "/media/b.mp4",
              "available_range": {
                "OTIO_SCHEMA": "TimeRange.1",
                "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
                "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 240.0 } } } }
        ] }
      ] }
    }"#;

#[test]
fn parses_cuts_and_gaps() {
    let doc = parse(CUTS).unwrap();
    assert_eq!(doc.title.as_deref(), Some("cuts"));
    assert_eq!(doc.fps, Seconds::from_integer(24));
    assert_eq!(doc.tracks.len(), 1);
    let items = &doc.tracks[0].items;
    assert_eq!(items.len(), 3);
    match &items[0] {
        OtioItem::Clip(c) => {
            assert_eq!(c.name, "a.mp4");
            assert_eq!(c.path, Path::new("/media/a.mp4"));
            assert_eq!(c.asset_in, Seconds::from_integer(2)); // 48/24
            assert_eq!(c.asset_out, Seconds::from_integer(4)); // 96/24
            assert_eq!(c.speed, Seconds::from_integer(1));
        }
        _ => panic!("expected clip"),
    }
    assert_eq!(items[1], OtioItem::Gap(Seconds::from_integer(1)));
    assert!(doc.warnings.is_empty());
}

#[test]
fn refuses_a_zero_media_rate() {
    let bad = CUTS.replace(
        "\"rate\": 24.0, \"value\": 240.0",
        "\"rate\": 0.0, \"value\": 240.0",
    );
    assert_eq!(
        parse(&bad),
        Err(OtioError::BadRate {
            name: "a.mp4".into()
        })
    );
}

#[test]
fn refuses_a_tiny_media_rate_instead_of_overflowing() {
    let bad = CUTS.replace(
        "\"rate\": 24.0, \"value\": 240.0",
        "\"rate\": 1e-18, \"value\": 240.0",
    );
    assert_eq!(
        parse(&bad),
        Err(OtioError::BadRate {
            name: "a.mp4".into()
        })
    );
}

#[test]
fn refuses_a_source_span_sum_that_overflows() {
    let bad = CUTS
            .replace(
                "\"rate\": 24.0, \"value\": 48.0 },\n              \"duration\"",
                "\"rate\": 1.0, \"value\": 4000000000000000000.0 },\n              \"duration\"",
            )
            .replace(
                "\"rate\": 24.0, \"value\": 48.0 } },",
                "\"rate\": 1.0, \"value\": 6000000000000000000.0 } },",
            )
            .replace(
                "\"duration\":   { \"OTIO_SCHEMA\": \"RationalTime.1\", \"rate\": 24.0, \"value\": 240.0 } } } },",
                "\"duration\":   { \"OTIO_SCHEMA\": \"RationalTime.1\", \"rate\": 1.0, \"value\": 240.0 } } } },",
            );
    assert_eq!(
        parse(&bad),
        Err(OtioError::BadRate {
            name: "a.mp4".into()
        })
    );
}

#[test]
fn builds_timeline_in_order() {
    let doc = parse(CUTS).unwrap();
    let timeline = build(&doc, &|p| match p.to_str() {
        Some("/media/a.mp4") => Some(7),
        Some("/media/b.mp4") => Some(9),
        _ => None,
    })
    .unwrap();
    assert_eq!(timeline.tracks.len(), 1);
    let segs = &timeline.tracks[0].segments;
    assert_eq!(segs.len(), 3);
    match (&segs[0], &segs[2]) {
        (Segment::Clip(a), Segment::Clip(b)) => {
            assert_eq!((a.asset, b.asset), (7, 9));
            // ids are assigned in document order
            assert_eq!((a.id, b.id), (1, 2));
        }
        _ => panic!("expected clips at 0 and 2"),
    }
    assert_eq!(timeline.end(), Seconds::from_integer(6)); // 2 + 1 + 3
}

#[test]
fn rate_conform_is_derived() {
    // Project 24, media 30000/1001: Kdenlive writes the range in project
    // frames. speed = 24 / (30000/1001) = 1001/1250; source seconds =
    // frames / media_rate.
    let doc = parse(
            r#"{ "OTIO_SCHEMA": "Timeline.1", "tracks": { "OTIO_SCHEMA": "Stack.1", "children": [
              { "OTIO_SCHEMA": "Track.1", "kind": "Video",
                "source_range": { "OTIO_SCHEMA": "TimeRange.1",
                  "duration": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 37538.0 } },
                "children": [
                { "OTIO_SCHEMA": "Clip.2", "name": "C0004.MP4",
                  "source_range": { "OTIO_SCHEMA": "TimeRange.1",
                    "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 126.0 },
                    "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 1024.0 } },
                  "media_references": { "DEFAULT_MEDIA": { "OTIO_SCHEMA": "ExternalReference.1",
                    "target_url": "/media/C0004.MP4",
                    "available_range": { "OTIO_SCHEMA": "TimeRange.1",
                      "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 29.97002997002997, "value": 0.0 },
                      "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 29.97002997002997, "value": 1021.0 } } } } }
              ] }
            ] } }"#,
        )
        .unwrap();
    let OtioItem::Clip(c) = &doc.tracks[0].items[0] else {
        panic!("expected clip");
    };
    assert_eq!(c.speed, Seconds::new(1001, 1250)); // 24 / (30000/1001)
    // asset_in = 126 frames / 29.97 ≈ 4.2042 s
    assert_eq!(c.asset_in, Seconds::new(126 * 1001, 30000));
    assert_eq!(c.asset_out, Seconds::new(1150 * 1001, 30000));
    // timeline duration = 1024 / 24, i.e. the project frame span
    assert_eq!(c.asset_out - c.asset_in, Seconds::new(1024 * 1001, 30000));
    // ... and (asset_out - asset_in) / speed == 1024/24
    assert_eq!((c.asset_out - c.asset_in) / c.speed, Seconds::new(1024, 24));
}

#[test]
fn build_normalizes_available_origin() {
    // Resolve-compatible ranges are timecode-absolute: available starts at the
    // file's embedded 01:00:00:00 (86400 @ 24), and source starts 1 s after it.
    let doc = parse(
        r#"{ "OTIO_SCHEMA": "Timeline.1", "tracks": { "OTIO_SCHEMA": "Stack.1", "children": [
          { "OTIO_SCHEMA": "Track.1", "kind": "Video", "children": [
            { "OTIO_SCHEMA": "Clip.2", "name": "a.mp4",
              "source_range": { "OTIO_SCHEMA": "TimeRange.1",
                "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 86424.0 },
                "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 24.0 } },
              "media_references": { "DEFAULT_MEDIA": { "OTIO_SCHEMA": "ExternalReference.1",
                "target_url": "/m/a.mp4",
                "available_range": { "OTIO_SCHEMA": "TimeRange.1",
                  "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 86400.0 },
                  "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 240.0 } } } } }
          ] }
        ] } }"#,
    )
    .unwrap();
    let OtioItem::Clip(c) = &doc.tracks[0].items[0] else {
        panic!("expected clip");
    };
    assert_eq!(c.asset_in, Seconds::from_integer(1));
    assert_eq!(c.asset_out, Seconds::from_integer(2));
    assert_eq!(
        c.available,
        Some((Seconds::from_integer(0), Seconds::from_integer(10)))
    );
    let timeline = build(&doc, &|_| Some(5)).unwrap();
    let Segment::Clip(clip) = &timeline.tracks[0].segments[0] else {
        panic!("expected clip");
    };
    assert_eq!(clip.asset_in, Seconds::from_integer(1));
    assert_eq!(clip.asset_out, Seconds::from_integer(2));
}

#[test]
fn refuses_a_source_range_before_the_available_origin() {
    let bad = parse(
        r#"{ "OTIO_SCHEMA": "Timeline.1", "tracks": { "OTIO_SCHEMA": "Stack.1", "children": [
          { "OTIO_SCHEMA": "Track.1", "kind": "Video", "children": [
            { "OTIO_SCHEMA": "Clip.2", "name": "before.mp4",
              "source_range": { "OTIO_SCHEMA": "TimeRange.1",
                "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
                "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 24.0 } },
              "media_references": { "DEFAULT_MEDIA": { "OTIO_SCHEMA": "ExternalReference.1",
                "target_url": "/m/before.mp4",
                "available_range": { "OTIO_SCHEMA": "TimeRange.1",
                  "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 86400.0 },
                  "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 240.0 } } } } }
          ] }
        ] } }"#,
    );
    assert_eq!(
        bad,
        Err(OtioError::SourceBeforeAvailable {
            name: "before.mp4".into()
        })
    );
}

#[test]
fn versioned_schema_names_are_accepted() {
    // Clip.2 with the media_references map must parse like Clip.1.
    let doc = parse(&CUTS.replace("\"Clip.1\"", "\"Clip.2\"")).unwrap();
    assert_eq!(doc.tracks[0].items.len(), 3);
}

#[test]
fn tracks_are_preserved_with_kind_and_mute() {
    let doc = parse(
            r#"{ "OTIO_SCHEMA": "Timeline.1", "tracks": { "OTIO_SCHEMA": "Stack.1", "children": [
              { "OTIO_SCHEMA": "Track.1", "kind": "Video", "enabled": false, "children": [
                { "OTIO_SCHEMA": "Clip.1", "name": "a.mp4",
                  "source_range": { "OTIO_SCHEMA": "TimeRange.1",
                    "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
                    "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 24.0 } },
                  "media_reference": { "OTIO_SCHEMA": "ExternalReference.1", "target_url": "/m/a.mp4" } }
              ] },
              { "OTIO_SCHEMA": "Track.1", "kind": "Audio", "children": [
                { "OTIO_SCHEMA": "Clip.1", "name": "a.mp4",
                  "source_range": { "OTIO_SCHEMA": "TimeRange.1",
                    "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
                    "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 24.0 } },
                  "media_reference": { "OTIO_SCHEMA": "ExternalReference.1", "target_url": "/m/a.mp4" } }
              ] }
            ] } }"#,
        )
        .unwrap();
    assert_eq!(doc.tracks.len(), 2);
    assert_eq!(doc.tracks[0].kind, TrackKind::Video);
    assert!(doc.tracks[0].muted);
    assert_eq!(doc.tracks[1].kind, TrackKind::Audio);
    assert!(!doc.tracks[1].muted);
}

#[test]
fn empty_tracks_are_skipped() {
    // Kdenlive exports its unused tracks; they must not come back as rows.
    let doc = parse(
            r#"{ "OTIO_SCHEMA": "Timeline.1", "tracks": { "OTIO_SCHEMA": "Stack.1", "children": [
              { "OTIO_SCHEMA": "Track.1", "kind": "Video", "children": [
                { "OTIO_SCHEMA": "Clip.1", "name": "a.mp4",
                  "source_range": { "OTIO_SCHEMA": "TimeRange.1",
                    "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
                    "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 24.0 } },
                  "media_reference": { "OTIO_SCHEMA": "ExternalReference.1", "target_url": "/m/a.mp4" } }
              ] },
              { "OTIO_SCHEMA": "Track.1", "kind": "Video", "children": [] },
              { "OTIO_SCHEMA": "Track.1", "kind": "Audio", "children": [] }
            ] } }"#,
        )
        .unwrap();
    assert_eq!(doc.tracks.len(), 1, "empty tracks dropped");
    assert_eq!(doc.tracks[0].kind, TrackKind::Video);
}

#[test]
fn an_audio_only_document_builds_with_an_empty_base_video_track() {
    let doc = parse(
            r#"{ "OTIO_SCHEMA": "Timeline.1", "tracks": { "OTIO_SCHEMA": "Stack.1", "children": [
              { "OTIO_SCHEMA": "Track.1", "kind": "Video", "name": "V1", "children": [] },
              { "OTIO_SCHEMA": "Track.1", "kind": "Audio", "name": "A1", "children": [
                { "OTIO_SCHEMA": "Clip.2", "name": "mic.wav",
                  "source_range": { "OTIO_SCHEMA": "TimeRange.1",
                    "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 30.0, "value": 0.0 },
                    "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 30.0, "value": 60.0 } },
                  "media_references": { "DEFAULT_MEDIA": { "OTIO_SCHEMA": "ExternalReference.1",
                    "target_url": "/m/mic.wav" } } }
              ] }
            ] } }"#,
        )
        .unwrap();
    assert_eq!(doc.tracks.len(), 1, "empty V1 skipped");
    assert_eq!(doc.tracks[0].kind, TrackKind::Audio);
    let timeline = build(&doc, &|_| Some(7)).unwrap();
    assert_eq!(timeline.tracks.len(), 2, "empty base video + audio");
    assert_eq!(timeline.tracks[0].kind, TrackKind::Video);
    assert!(
        timeline.tracks[0].segments.is_empty(),
        "no invented picture"
    );
    assert_eq!(timeline.tracks[1].kind, TrackKind::Audio);
    assert_eq!(timeline.tracks[1].segments.len(), 1);
    assert_eq!(timeline.end(), Seconds::from_integer(2));
    timeline.validate().expect("an empty video track is valid");
}

#[test]
fn a_timeline_with_only_empty_tracks_is_refused() {
    let empty = r#"{ "OTIO_SCHEMA": "Timeline.1", "tracks": { "OTIO_SCHEMA": "Stack.1", "children": [
      { "OTIO_SCHEMA": "Track.1", "kind": "Video", "children": [] },
      { "OTIO_SCHEMA": "Track.1", "kind": "Audio", "children": [] }
    ] } }"#;
    assert_eq!(parse(empty), Err(OtioError::NoTracks));
}

#[test]
fn transitions_and_nesting_are_warned_not_silent() {
    let doc = parse(
            r#"{ "OTIO_SCHEMA": "Timeline.1", "tracks": { "OTIO_SCHEMA": "Stack.1", "children": [
              { "OTIO_SCHEMA": "Track.1", "kind": "Video", "children": [
                { "OTIO_SCHEMA": "Transition.1", "name": "t" },
                { "OTIO_SCHEMA": "Stack.1", "children": [] },
                { "OTIO_SCHEMA": "Clip.1", "name": "a.mp4",
                  "source_range": { "OTIO_SCHEMA": "TimeRange.1",
                    "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
                    "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 24.0 } },
                  "media_reference": { "OTIO_SCHEMA": "ExternalReference.1", "target_url": "/m/a.mp4" } }
              ] }
            ] } }"#,
        )
        .unwrap();
    assert_eq!(doc.warnings.len(), 2, "{:?}", doc.warnings);
    assert!(doc.warnings[0].contains("transition"));
    assert!(doc.warnings[1].contains("nested"));
}

#[test]
fn clip_effects_warn_not_silent() {
    // Standard OTIO speed is a LinearTimeWarp effect and is imported into
    // the clip speed; unknown effects still warn rather than silently
    // playing at the wrong rate.
    let doc = parse(
            r#"{ "OTIO_SCHEMA": "Timeline.1", "tracks": { "OTIO_SCHEMA": "Stack.1", "children": [
              { "OTIO_SCHEMA": "Track.1", "kind": "Video", "children": [
                { "OTIO_SCHEMA": "Clip.1", "name": "sped.mp4",
                  "source_range": { "OTIO_SCHEMA": "TimeRange.1",
                    "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
                    "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 24.0 } },
                  "effects": [ { "OTIO_SCHEMA": "LinearTimeWarp.1", "time_scalar": 2.0 } ],
                  "media_reference": { "OTIO_SCHEMA": "ExternalReference.1",
                    "target_url": "/m/sped.mp4" } }
              ] }
            ] } }"#,
        )
        .unwrap();
    assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
    match &doc.tracks[0].items[0] {
        OtioItem::Clip(c) => {
            assert_eq!(c.speed, Seconds::from_integer(2));
            assert_eq!(c.asset_in, Seconds::from_integer(0));
            // A 1 s timeline span at 2x reads 2 s of media.
            assert_eq!(c.asset_out, Seconds::from_integer(2));
        }
        other => panic!("expected clip, got {other:?}"),
    }
    let warped = parse(
            r#"{ "OTIO_SCHEMA": "Timeline.1", "tracks": { "OTIO_SCHEMA": "Stack.1", "children": [
              { "OTIO_SCHEMA": "Track.1", "kind": "Video", "children": [
                { "OTIO_SCHEMA": "Clip.1", "name": "frozen.mp4",
                  "source_range": { "OTIO_SCHEMA": "TimeRange.1",
                    "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
                    "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 24.0 } },
                  "effects": [ { "OTIO_SCHEMA": "FreezeFrame.1" } ],
                  "media_reference": { "OTIO_SCHEMA": "ExternalReference.1",
                    "target_url": "/m/frozen.mp4" } }
              ] }
            ] } }"#,
        )
        .unwrap();
    assert_eq!(warped.warnings.len(), 1, "{:?}", warped.warnings);
    assert!(
        warped.warnings[0].contains("FreezeFrame"),
        "{:?}",
        warped.warnings
    );
    assert_eq!(warped.tracks[0].items.len(), 1);

    // An empty effects list is not a warning.
    let doc = parse(
            r#"{ "OTIO_SCHEMA": "Timeline.1", "tracks": { "OTIO_SCHEMA": "Stack.1", "children": [
              { "OTIO_SCHEMA": "Track.1", "kind": "Video", "children": [
                { "OTIO_SCHEMA": "Clip.1", "name": "plain.mp4",
                  "source_range": { "OTIO_SCHEMA": "TimeRange.1",
                    "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
                    "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 24.0 } },
                  "effects": [],
                  "media_reference": { "OTIO_SCHEMA": "ExternalReference.1",
                    "target_url": "/m/plain.mp4" } }
              ] }
            ] } }"#,
        )
        .unwrap();
    assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
}

#[test]
fn file_url_is_decoded_and_keeps_the_raw_path() {
    let (path, raw) = url_path_variants("file:///home/a/my%20clip.mov");
    assert_eq!(path, Path::new("/home/a/my clip.mov"));
    assert_eq!(raw, Path::new("/home/a/my%20clip.mov"));
    assert_eq!(
        url_path_variants("file://localhost/x/y").0,
        Path::new("/x/y")
    );
    let plain = url_path_variants("/plain/path.mp4");
    assert_eq!(plain.0, Path::new("/plain/path.mp4"));
    assert_eq!(plain.1, Path::new("/plain/path.mp4"));
}

#[test]
fn build_carries_speed() {
    let doc = parse(
            r#"{ "OTIO_SCHEMA": "Timeline.1", "tracks": { "OTIO_SCHEMA": "Stack.1", "children": [
              { "OTIO_SCHEMA": "Track.1", "kind": "Video", "children": [
                { "OTIO_SCHEMA": "Clip.2", "name": "slow.mp4",
                  "source_range": { "OTIO_SCHEMA": "TimeRange.1",
                    "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
                    "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 240.0 } },
                  "media_references": { "DEFAULT_MEDIA": { "OTIO_SCHEMA": "ExternalReference.1",
                    "target_url": "/m/slow.mp4",
                    "available_range": { "OTIO_SCHEMA": "TimeRange.1",
                      "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 29.97, "value": 0.0 },
                      "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 29.97, "value": 300.0 } } } } }
              ] }
            ] } }"#,
        )
        .unwrap();
    let timeline = build(&doc, &|_| Some(1)).unwrap();
    let Segment::Clip(c) = &timeline.tracks[0].segments[0] else {
        panic!("expected clip");
    };
    assert_eq!(c.speed, Seconds::from_integer(24) / Seconds::new(2997, 100));
    // Timeline duration is the project frame span, 240/24 = 10 s.
    assert_eq!(c.duration(), Seconds::from_integer(10));
}

#[test]
fn rejects_non_timeline() {
    assert!(matches!(
        parse(r#"{ "OTIO_SCHEMA": "Clip.1" }"#),
        Err(OtioError::NotTimeline(_))
    ));
    assert!(matches!(parse("not json"), Err(OtioError::Json(_))));
}

#[test]
fn conform_and_linear_timewarp_multiply() {
    // Project 24 over media 30 gives conform 4/5; a 2x time scalar makes
    // playback speed 8/5. A 1 s timeline clip consumes 1 s * 8/5 = 8/5 s
    // of media, so the clip stays 1 s long after building.
    let doc = parse(
            r#"{ "OTIO_SCHEMA": "Timeline.1", "tracks": { "OTIO_SCHEMA": "Stack.1", "children": [
              { "OTIO_SCHEMA": "Track.1", "kind": "Video", "children": [
                { "OTIO_SCHEMA": "Clip.1", "name": "mix.mp4",
                  "source_range": { "OTIO_SCHEMA": "TimeRange.1",
                    "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
                    "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 24.0 } },
                  "effects": [ { "OTIO_SCHEMA": "LinearTimeWarp.1", "time_scalar": 2.0 } ],
                  "media_reference": { "OTIO_SCHEMA": "ExternalReference.1",
                    "target_url": "/m/mix.mp4",
                    "available_range": { "OTIO_SCHEMA": "TimeRange.1",
                      "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 30.0, "value": 0.0 },
                      "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 30.0, "value": 300.0 } } } }
              ] }
            ] } }"#,
        )
        .unwrap();
    assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
    match &doc.tracks[0].items[0] {
        OtioItem::Clip(c) => {
            assert_eq!(c.speed, Seconds::new(8, 5));
            assert_eq!(c.asset_in, Seconds::from_integer(0));
            assert_eq!(c.asset_out, Seconds::new(8, 5));
        }
        other => panic!("expected clip, got {other:?}"),
    }
    let timeline = build(&doc, &|_| Some(1)).unwrap();
    let Segment::Clip(c) = &timeline.tracks[0].segments[0] else {
        panic!("expected clip");
    };
    assert_eq!(c.duration(), Seconds::from_integer(1));
}

#[test]
fn stack_point_markers_parse_and_other_markers_warn() {
    const WITH_MARKERS: &str = r#"{ "OTIO_SCHEMA": "Timeline.1", "tracks": {
      "OTIO_SCHEMA": "Stack.1",
      "markers": [
        { "OTIO_SCHEMA": "Marker.2", "name": "Intro", "color": "BLUE",
          "marked_range": { "OTIO_SCHEMA": "TimeRange.1",
            "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 12.0 },
            "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 } } },
        { "OTIO_SCHEMA": "Marker.2", "name": "", "color": "BLUE",
          "marked_range": { "OTIO_SCHEMA": "TimeRange.1",
            "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 36.0 },
            "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 } } },
        { "OTIO_SCHEMA": "Marker.2", "name": "Range",
          "marked_range": { "OTIO_SCHEMA": "TimeRange.1",
            "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 48.0 },
            "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 24.0 } } },
        { "OTIO_SCHEMA": "Marker.2", "name": "Broken" },
        { "OTIO_SCHEMA": "Effect.1", "name": "not a marker" }
      ],
      "children": [
        { "OTIO_SCHEMA": "Track.1", "kind": "Video", "children": [
          { "OTIO_SCHEMA": "Clip.1", "name": "a.mp4",
            "source_range": { "OTIO_SCHEMA": "TimeRange.1",
              "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
              "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 24.0 } },
            "media_reference": { "OTIO_SCHEMA": "ExternalReference.1", "target_url": "/m/a.mp4" } }
        ] }
      ] } }"#;
    let doc = parse(WITH_MARKERS).unwrap();
    assert_eq!(
        doc.markers,
        vec![
            OtioMarker {
                name: Some("Intro".into()),
                time: Seconds::new(1, 2),
            },
            OtioMarker {
                name: None,
                time: Seconds::new(3, 2),
            },
        ]
    );
    assert_eq!(doc.warnings.len(), 3, "{:?}", doc.warnings);
    assert!(doc.warnings[0].contains("non-zero duration"));
    assert!(doc.warnings[1].contains("missing marked_range"));
    assert!(doc.warnings[2].contains("unsupported schema"));
}

#[test]
fn dissolve_without_handles_and_unknown_transition_types_warn_and_keep_clips() {
    const NO_HANDLES: &str = r#"{ "OTIO_SCHEMA": "Timeline.1", "tracks": {
      "OTIO_SCHEMA": "Stack.1", "children": [
        { "OTIO_SCHEMA": "Track.1", "kind": "Video", "children": [
          { "OTIO_SCHEMA": "Clip.1", "name": "a.mp4",
            "source_range": { "OTIO_SCHEMA": "TimeRange.1",
              "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
              "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 48.0 } },
            "media_reference": { "OTIO_SCHEMA": "ExternalReference.1", "target_url": "/m/a.mp4" } },
          { "OTIO_SCHEMA": "Transition.1", "name": "x", "transition_type": "SMPTE_Dissolve",
            "in_offset": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 12.0 },
            "out_offset": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 12.0 } },
          { "OTIO_SCHEMA": "Clip.1", "name": "b.mp4",
            "source_range": { "OTIO_SCHEMA": "TimeRange.1",
              "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
              "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 48.0 } },
            "media_reference": { "OTIO_SCHEMA": "ExternalReference.1", "target_url": "/m/b.mp4" } }
        ] }
      ] } }"#;
    let doc = parse(NO_HANDLES).unwrap();
    assert_eq!(doc.warnings.len(), 1, "{:?}", doc.warnings);
    assert!(
        doc.warnings[0].contains("missing available range"),
        "{:?}",
        doc.warnings
    );
    assert_eq!(doc.tracks[0].items.len(), 2, "clips stay as parsed");
    let timeline = build(&doc, &|_| Some(1)).unwrap();
    assert_eq!(timeline.tracks[0].segments.len(), 2);
    assert_eq!(timeline.end(), Seconds::from_integer(4));

    let unsupported = NO_HANDLES.replace("SMPTE_Dissolve", "SMPTE_Fade");
    let doc = parse(&unsupported).unwrap();
    assert_eq!(doc.warnings.len(), 1, "{:?}", doc.warnings);
    assert!(
        doc.warnings[0].contains("only SMPTE_Dissolve"),
        "{:?}",
        doc.warnings
    );
    assert_eq!(doc.tracks[0].items.len(), 2);
}

#[test]
fn audio_track_dissolve_warns_and_keeps_clips() {
    let doc = parse(
        r#"{ "OTIO_SCHEMA": "Timeline.1", "tracks": { "OTIO_SCHEMA": "Stack.1", "children": [
          { "OTIO_SCHEMA": "Track.1", "kind": "Video", "children": [
            { "OTIO_SCHEMA": "Clip.1", "name": "video.mp4",
              "source_range": { "OTIO_SCHEMA": "TimeRange.1",
                "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
                "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 24.0 } },
              "media_reference": { "OTIO_SCHEMA": "ExternalReference.1", "target_url": "/m/v.mp4" } }
          ] },
          { "OTIO_SCHEMA": "Track.1", "kind": "Audio", "children": [
            { "OTIO_SCHEMA": "Clip.1", "name": "a.mp4",
              "source_range": { "OTIO_SCHEMA": "TimeRange.1",
                "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
                "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 45.0 } },
              "media_reference": { "OTIO_SCHEMA": "ExternalReference.1", "target_url": "/m/a.mp4" } },
            { "OTIO_SCHEMA": "Transition.1", "name": "x", "transition_type": "SMPTE_Dissolve",
              "in_offset": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 15.0 },
              "out_offset": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 15.0 } },
            { "OTIO_SCHEMA": "Clip.1", "name": "b.mp4",
              "source_range": { "OTIO_SCHEMA": "TimeRange.1",
                "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 15.0 },
                "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 45.0 } },
              "media_reference": { "OTIO_SCHEMA": "ExternalReference.1", "target_url": "/m/b.mp4" } }
          ] }
        ] } }"#,
    )
    .unwrap();
    assert_eq!(doc.warnings.len(), 1, "{:?}", doc.warnings);
    assert!(
        doc.warnings[0].contains("video tracks only"),
        "{:?}",
        doc.warnings
    );
    assert_eq!(
        doc.tracks
            .iter()
            .find(|t| t.kind == TrackKind::Audio)
            .unwrap()
            .items
            .len(),
        2,
        "audio clips stay"
    );
    let timeline = build(&doc, &|_| Some(1)).unwrap();
    assert!(timeline.tracks.iter().all(|t| {
        t.segments
            .iter()
            .all(|s| !matches!(s, Segment::Transition(_)))
    }));
}

#[test]
fn zero_duration_clip_is_warned_not_silently_dropped() {
    let doc = parse(
        r#"{ "OTIO_SCHEMA": "Timeline.1", "tracks": { "OTIO_SCHEMA": "Stack.1", "children": [
          { "OTIO_SCHEMA": "Track.1", "kind": "Video", "children": [
            { "OTIO_SCHEMA": "Clip.1", "name": "a.mp4",
              "source_range": { "OTIO_SCHEMA": "TimeRange.1",
                "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
                "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 24.0 } },
              "media_reference": { "OTIO_SCHEMA": "ExternalReference.1", "target_url": "/m/a.mp4" } },
            { "OTIO_SCHEMA": "Clip.1", "name": "zero.mp4",
              "source_range": { "OTIO_SCHEMA": "TimeRange.1",
                "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
                "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 } },
              "media_reference": { "OTIO_SCHEMA": "ExternalReference.1", "target_url": "/m/z.mp4" } },
            { "OTIO_SCHEMA": "Clip.1", "name": "b.mp4",
              "source_range": { "OTIO_SCHEMA": "TimeRange.1",
                "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
                "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 24.0 } },
              "media_reference": { "OTIO_SCHEMA": "ExternalReference.1", "target_url": "/m/b.mp4" } }
          ] }
        ] } }"#,
    )
    .unwrap();
    assert_eq!(doc.warnings.len(), 1, "{:?}", doc.warnings);
    assert!(
        doc.warnings[0].contains("non-positive duration"),
        "{:?}",
        doc.warnings
    );
    assert_eq!(
        doc.tracks[0].items.len(),
        2,
        "zero clip was explicitly skipped"
    );
}

#[test]
fn short_clip_drops_transition_not_clip_and_warning_says_so() {
    let doc = parse(
        r#"{ "OTIO_SCHEMA": "Timeline.1", "tracks": { "OTIO_SCHEMA": "Stack.1", "children": [
          { "OTIO_SCHEMA": "Track.1", "kind": "Video", "children": [
            { "OTIO_SCHEMA": "Clip.1", "name": "shortA",
              "source_range": { "OTIO_SCHEMA": "TimeRange.1",
                "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
                "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 15.0 } },
              "media_reference": { "OTIO_SCHEMA": "ExternalReference.1", "target_url": "/m/a.mp4",
                "available_range": { "OTIO_SCHEMA": "TimeRange.1",
                  "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
                  "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 300.0 } } } },
            { "OTIO_SCHEMA": "Transition.1", "name": "x", "transition_type": "SMPTE_Dissolve",
              "in_offset": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 15.0 },
              "out_offset": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 15.0 } },
            { "OTIO_SCHEMA": "Clip.1", "name": "B",
              "source_range": { "OTIO_SCHEMA": "TimeRange.1",
                "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 15.0 },
                "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 45.0 } },
              "media_reference": { "OTIO_SCHEMA": "ExternalReference.1", "target_url": "/m/b.mp4",
                "available_range": { "OTIO_SCHEMA": "TimeRange.1",
                  "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
                  "duration":   { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 300.0 } } } }
          ] }
        ] } }"#,
    )
    .unwrap();
    assert_eq!(doc.warnings.len(), 1, "{:?}", doc.warnings);
    assert!(
        doc.warnings[0].contains("transitions skipped")
            && !doc.warnings[0]
                .contains("clip \"shortA\" too short for adjacent transitions; skipped"),
        "{:?}",
        doc.warnings
    );
    assert_eq!(doc.tracks[0].items.len(), 2, "both clips stay");
    let timeline = build(&doc, &|_| Some(1)).unwrap();
    assert_eq!(timeline.tracks[0].segments.len(), 2);
    assert!(timeline.tracks.iter().all(|t| {
        t.segments
            .iter()
            .all(|s| !matches!(s, Segment::Transition(_)))
    }));
}

#[test]
fn refuses_invalid_available_start_rate_when_duration_rate_is_valid() {
    let bad = CUTS.replacen(
        "\"available_range\": {\n                \"OTIO_SCHEMA\": \"TimeRange.1\",\n                \"start_time\": { \"OTIO_SCHEMA\": \"RationalTime.1\", \"rate\": 24.0, \"value\": 0.0 }",
        "\"available_range\": {\n                \"OTIO_SCHEMA\": \"TimeRange.1\",\n                \"start_time\": { \"OTIO_SCHEMA\": \"RationalTime.1\", \"rate\": 0.0, \"value\": 0.0 }",
        1,
    );
    assert_eq!(
        parse(&bad),
        Err(OtioError::BadRate {
            name: "a.mp4".into()
        })
    );
}

#[test]
fn build_resolved_distinguishes_raw_and_decoded_paths() {
    let rt = |value: i64| {
        serde_json::json!({
            "OTIO_SCHEMA": "RationalTime.1",
            "rate": 24.0,
            "value": value,
        })
    };
    let clip = |name: &str, url: &str| {
        serde_json::json!({
            "OTIO_SCHEMA": "Clip.1",
            "name": name,
            "source_range": {
                "OTIO_SCHEMA": "TimeRange.1",
                "start_time": rt(0),
                "duration": rt(24),
            },
            "media_reference": {
                "OTIO_SCHEMA": "ExternalReference.1",
                "target_url": url,
            },
        })
    };
    let raw = serde_json::json!({
        "OTIO_SCHEMA": "Timeline.1",
        "name": "raw",
        "tracks": {
            "OTIO_SCHEMA": "Stack.1",
            "children": [{
                "OTIO_SCHEMA": "Track.1",
                "kind": "Video",
                "children": [
                    clip("encoded", "file:///media/clip%20name.mp4"),
                    clip("decoded", "file:///media/clip name.mp4"),
                ],
            }],
        },
    });
    let doc = parse(&raw.to_string()).unwrap();
    let timeline = build_resolved(&doc, &|c| match c.raw_path.to_str() {
        Some("/media/clip%20name.mp4") => Some(1),
        Some("/media/clip name.mp4") => Some(2),
        _ => None,
    })
    .unwrap();
    let assets: Vec<u32> = timeline.tracks[0]
        .segments
        .iter()
        .map(|s| match s {
            Segment::Clip(c) => c.asset,
            _ => panic!("expected clip"),
        })
        .collect();
    assert_eq!(assets, vec![1, 2]);
}

#[test]
fn nested_tracks_refuse_with_a_deliberate_warning() {
    let mut value: serde_json::Value = serde_json::from_str(CUTS).unwrap();
    let children = value["tracks"]["children"][0]["children"]
        .as_array_mut()
        .unwrap();
    children.push(serde_json::json!({
        "OTIO_SCHEMA": "Stack.1",
        "name": "nested",
        "children": [],
    }));
    children.push(serde_json::json!({
        "OTIO_SCHEMA": "Track.1",
        "kind": "Video",
        "children": [],
    }));
    let doc = parse(&value.to_string()).unwrap();
    assert!(
        doc.warnings
            .iter()
            .any(|w| w.contains("nested Stack") && w.contains("not mapped")),
        "{:?}",
        doc.warnings
    );
    assert!(
        doc.warnings
            .iter()
            .any(|w| w.contains("nested Track") && w.contains("not mapped")),
        "{:?}",
        doc.warnings
    );
    assert_eq!(
        doc.tracks[0].items.len(),
        3,
        "nested tracks contribute no items"
    );
}
