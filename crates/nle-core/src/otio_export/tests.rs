use super::*;
use crate::annotation::{Anchor, Annotation, AnnotationKind, AnnotationStatus, SourceRef};
use crate::project::Project;
use crate::provenance::{Actor, Provenance};
use crate::testing::probe_report;
use crate::time::Seconds;
use crate::timeline::{
    AdjustmentSegment, Clip, CropKey, Ease, Effect, EqKey, EqParams, Gap, Keyframe, LutKey,
    LutParams, MatteKey, MatteParams, OffsetKey, OffsetParams, ScaleKey, ScaleParams, Segment,
    TextSegment, TextStyle, TrackKind, Transition, TransitionKind, TransitionSource,
};
use serde_json::Value;

fn seconds(n: i64) -> Seconds {
    Seconds::from_integer(n)
}

mod image_matte;
mod lossy;
mod transitions;

fn fixture(fps: Seconds) -> Project {
    let mut p = Project::new();
    p.name = "Resolve export".into();
    p.fps = Some(fps);
    let (a, _) = p
        .add_asset("/media/cam a.mp4".into(), probe_report("10"))
        .expect("asset a");
    let (b, _) = p
        .add_asset("/media/mic.wav".into(), probe_report("10"))
        .expect("asset b");
    let mut fast = Clip::new(2, b, seconds(2), seconds(5));
    fast.speed = seconds(2);
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Gap(Gap {
            duration: seconds(1),
        }),
        Segment::Clip(Clip::new(1, a, seconds(1), seconds(4))),
        Segment::Gap(Gap {
            duration: seconds(1),
        }),
        Segment::Clip(fast),
    ];
    let audio = p.timeline.add_track(TrackKind::Audio);
    p.timeline.tracks[audio].segments =
        vec![Segment::Clip(Clip::new(3, a, seconds(0), seconds(2)))];
    p.timeline.tracks[audio].muted = true;
    p
}

fn resolver(path: &Path) -> Option<u32> {
    match path.to_str() {
        Some("/media/cam a.mp4") => Some(1),
        Some("/media/mic.wav") => Some(2),
        _ => None,
    }
}

#[test]
fn exports_a_resolve_shape_and_round_trips_cuts_gaps_and_mute() {
    let p = fixture(seconds(30));
    let out = export(&p, 1, Path::new("/project"), &OtioExportOptions::default()).expect("export");
    assert!(out.lossy.is_empty(), "{:?}", out.lossy);
    assert_eq!(out.track_count, 2);
    assert_eq!(out.clip_count, 3);
    let golden = include_str!("../../../../fixtures/expected/export-otio.otio");
    assert_eq!(
        out.json, golden,
        "canonical OTIO export matches the golden fixture"
    );
    let doc: Value = serde_json::from_str(&out.json).expect("OTIO JSON");
    assert_eq!(doc["OTIO_SCHEMA"], "Timeline.1");
    assert_eq!(doc["name"], "Resolve export");
    assert_eq!(
        doc["global_start_time"]["OTIO_SCHEMA"], "RationalTime.1",
        "{doc}"
    );
    let tracks = doc["tracks"]["children"].as_array().expect("tracks");
    assert_eq!(tracks.len(), 2);
    assert_eq!(tracks[0]["kind"], "Video");
    assert_eq!(tracks[0]["enabled"], true);
    assert_eq!(tracks[1]["kind"], "Audio");
    assert_eq!(tracks[1]["enabled"], false, "muted audio track");
    let children = tracks[0]["children"].as_array().expect("children");
    assert_eq!(children[0]["OTIO_SCHEMA"], "Gap.1");
    assert_eq!(children[1]["OTIO_SCHEMA"], "Clip.2");
    assert_eq!(
        children[1]["media_references"]["DEFAULT_MEDIA"]["OTIO_SCHEMA"],
        "ExternalReference.1"
    );

    // Raw path in the file URL: Resolve does not percent-decode target_url.
    assert_eq!(
        children[1]["media_references"]["DEFAULT_MEDIA"]["target_url"],
        "file:///media/cam a.mp4"
    );
    // 1 s @ 30 fps = 30 frames, start 30 frames, duration 90 frames.
    assert_eq!(children[0]["source_range"]["duration"]["value"], 30);
    assert_eq!(children[1]["source_range"]["start_time"]["value"], 30);
    assert_eq!(children[1]["source_range"]["duration"]["value"], 90);
    assert_eq!(children[1]["source_range"]["duration"]["rate"], 30.0);

    let parsed = crate::otio::parse(&out.json).expect("parse exported OTIO");
    assert_eq!(parsed.title.as_deref(), Some("Resolve export"));
    assert_eq!(parsed.fps, seconds(30));
    assert_eq!(parsed.tracks.len(), 2);
    assert!(parsed.tracks[1].muted);
    let built = crate::otio::build(&parsed, &resolver).expect("round-trip build");
    assert_eq!(built, p.timeline, "cuts, gaps, tracks and mute round-trip");
}

#[test]
fn relative_asset_paths_resolve_against_media_base() {
    let mut p = Project::new();
    p.fps = Some(seconds(24));
    let (a, _) = p
        .add_asset("sub/clip one.mp4".into(), probe_report("4"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments =
        vec![Segment::Clip(Clip::new(1, a, seconds(0), seconds(1)))];
    let out = export(
        &p,
        1,
        Path::new("/project dir"),
        &OtioExportOptions::default(),
    )
    .expect("export");
    let doc: Value = serde_json::from_str(&out.json).unwrap();
    let url = doc["tracks"]["children"][0]["children"][0]["media_references"]["DEFAULT_MEDIA"]
        ["target_url"]
        .as_str()
        .expect("url");
    assert_eq!(url, "file:///project dir/sub/clip one.mp4");
    let parsed = crate::otio::parse(&out.json).unwrap();
    match &parsed.tracks[0].items[0] {
        crate::otio::OtioItem::Clip(c) => {
            assert_eq!(c.path, Path::new("/project dir/sub/clip one.mp4"));
        }
        other => panic!("expected clip, got {other:?}"),
    }

    // A relative media base cannot anchor a file:// URL: typed refusal.
    assert_eq!(
        export(
            &p,
            1,
            Path::new("project dir"),
            &OtioExportOptions::default()
        ),
        Err(OtioExportError::RelativeBase(
            Path::new("project dir").into()
        ))
    );

    // Spaces, unicode and reserved characters stay raw and decode back.
    let mut p = Project::new();
    p.fps = Some(seconds(24));
    let (a, _) = p
        .add_asset("sub/café #1 100%.mp4".into(), probe_report("4"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments =
        vec![Segment::Clip(Clip::new(1, a, seconds(0), seconds(1)))];
    let out = export(
        &p,
        1,
        Path::new("/project dir"),
        &OtioExportOptions::default(),
    )
    .expect("unicode path export");
    let doc: Value = serde_json::from_str(&out.json).unwrap();
    let url = doc["tracks"]["children"][0]["children"][0]["media_references"]["DEFAULT_MEDIA"]
        ["target_url"]
        .as_str()
        .expect("url");
    assert_eq!(url, "file:///project dir/sub/café #1 100%.mp4");
    let parsed = crate::otio::parse(&out.json).unwrap();
    match &parsed.tracks[0].items[0] {
        crate::otio::OtioItem::Clip(c) => {
            assert_eq!(c.path, Path::new("/project dir/sub/café #1 100%.mp4"));
        }
        other => panic!("expected clip, got {other:?}"),
    }
}

#[test]
fn video_tracks_precede_audio_tracks_within_their_own_order() {
    let mut p = Project::new();
    p.fps = Some(seconds(30));
    let (a, _) = p
        .add_asset("/media/a.mp4".into(), probe_report("4"))
        .expect("asset");
    p.timeline.tracks[0].segments = vec![Segment::Clip(Clip::new(1, a, seconds(0), seconds(1)))];
    let audio = p.timeline.add_track(TrackKind::Audio);
    p.timeline.tracks[audio].segments =
        vec![Segment::Clip(Clip::new(2, a, seconds(0), seconds(1)))];
    let overlay = p.timeline.add_track(TrackKind::Video);
    p.timeline.tracks[overlay].segments =
        vec![Segment::Clip(Clip::new(3, a, seconds(0), seconds(1)))];
    let out = export(&p, 1, Path::new("/"), &OtioExportOptions::default()).expect("export");
    let doc: Value = serde_json::from_str(&out.json).unwrap();
    let tracks = doc["tracks"]["children"].as_array().unwrap();
    let kinds: Vec<&str> = tracks.iter().map(|t| t["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, vec!["Video", "Video", "Audio"]);
    assert_eq!(tracks[0]["name"], "V1");
    assert_eq!(tracks[1]["name"], "V2");
    assert_eq!(tracks[2]["name"], "A1");
}

#[test]
fn ntsc_rate_round_trips_exact_frames() {
    let fps = Seconds::new(30000, 1001);
    let mut p = Project::new();
    p.fps = Some(fps);
    let (a, _) = p
        .add_asset("/media/a.mp4".into(), probe_report("10"))
        .expect("asset");
    let thirty_frames = Seconds::new(1001, 1000);
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
        1,
        a,
        Seconds::from_integer(0),
        thirty_frames,
    ))];
    let out = export(&p, 1, Path::new("/"), &OtioExportOptions::default()).expect("export");
    let doc: Value = serde_json::from_str(&out.json).unwrap();
    let range = &doc["tracks"]["children"][0]["children"][0]["source_range"]["duration"];
    assert_eq!(range["value"], 30, "30 exact frames, not a float {range}");
    let parsed = crate::otio::parse(&out.json).expect("parse 29.97");
    assert_eq!(parsed.fps, fps, "the NTSC rate survives the boundary");
    let built = crate::otio::build(&parsed, &|path| {
        (path == Path::new("/media/a.mp4")).then_some(1)
    })
    .expect("build");
    assert_eq!(built, p.timeline);
}

#[test]
fn lossy_segments_and_effects_are_typed_and_strict_refuses() {
    let mut p = fixture(seconds(30));
    let crop_key = CropKey::of(seconds(1), 10.0, 0.0, 50.0, 100.0, Ease::Linear);
    let crop = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![crop_key],
        origin: seconds(0),
    };
    let eq = Effect::eq(0.0, 1.0, 1.0);
    let mut fast = Clip::new(2, 1, seconds(0), seconds(2));
    fast.speed = seconds(2);
    fast.effects = vec![crop, eq];
    let text = Segment::Text(TextSegment {
        id: 7,
        duration: seconds(1),
        text: "title".into(),
        style: TextStyle::default(),
    });
    let transition = Segment::Transition(Transition {
        id: 8,
        dur: seconds(1),
        kind: TransitionKind::Dissolve,
        a: TransitionSource::Clip {
            asset: 1,
            src_in: seconds(0),
            src_out: seconds(1),
            effects: Vec::new(),
            owner: None,
        },
        b: TransitionSource::Black,
    });
    p.timeline.tracks[0].segments = vec![Segment::Clip(fast), text, transition];
    p.timeline.tracks[1].segments.clear();
    let default = export(&p, 1, Path::new("/"), &OtioExportOptions::default())
        .expect("lossy export still writes");
    assert_eq!(default.lossy.len(), 4, "{:?}", default.lossy);
    let kinds: Vec<&LossyKind> = default.lossy.iter().map(|f| &f.kind).collect();
    assert!(matches!(
        kinds[0],
        LossyKind::Effect {
            kind: "crop",
            keyed: true
        }
    ));
    assert!(matches!(
        kinds[1],
        LossyKind::Effect {
            kind: "eq",
            keyed: false
        }
    ));
    assert!(matches!(kinds[2], LossyKind::Text));
    assert!(matches!(kinds[3], LossyKind::Transition));
    assert_eq!(default.lossy[0].track, Some(0));
    assert_eq!(default.lossy[0].segment, Some(2));
    assert_eq!(default.lossy[2].segment, Some(7));
    assert_eq!(default.lossy[3].segment, Some(8));
    let warnings: Vec<String> = default.lossy.iter().map(ToString::to_string).collect();
    assert!(warnings[0].contains("effect crop (keyed)"), "{warnings:?}");
    assert!(warnings[2].contains("text #7"), "{warnings:?}");
    assert!(warnings[3].contains("transition #8"), "{warnings:?}");
    // Speed is exported as LinearTimeWarp now, not lossy.
    let parsed_json: Value = serde_json::from_str(&default.json).unwrap();
    assert_eq!(
        parsed_json["tracks"]["children"][0]["children"][0]["effects"][0]["OTIO_SCHEMA"],
        "LinearTimeWarp.1"
    );

    // Placeholders keep timeline duration: 1 s fast clip + 1 s text + 1 s blend.
    let parsed = crate::otio::parse(&default.json).expect("parse lossy export");
    assert_eq!(parsed.tracks.len(), 1, "empty tracks are still emitted");
    assert_eq!(parsed.tracks[0].items.len(), 3);
    assert!(matches!(parsed.tracks[0].items[1], crate::otio::OtioItem::Gap(d) if d == seconds(1)));
    assert!(matches!(parsed.tracks[0].items[2], crate::otio::OtioItem::Gap(d) if d == seconds(1)));
    assert_eq!(parsed.warnings, Vec::<String>::new(), "valid OTIO shape");

    let strict = export(&p, 1, Path::new("/"), &OtioExportOptions { strict: true })
        .expect_err("strict refuses lossy mappings");
    assert_eq!(strict, OtioExportError::Lossy(default.lossy));
}

#[test]
fn an_adjustment_layer_exports_as_a_lossy_gap_with_a_warning() {
    let mut p = fixture(seconds(30));
    p.timeline.tracks[0].segments = vec![
        Segment::Clip(Clip::new(1, 1, seconds(0), seconds(1))),
        Segment::Adjustment(AdjustmentSegment {
            id: 5,
            duration: seconds(2),
            effects: vec![Effect::eq(0.2, 1.0, 0.0)],
        }),
    ];
    p.timeline.tracks[1].segments.clear();
    let out = export(&p, 1, Path::new("/"), &OtioExportOptions::default()).expect("export");
    assert_eq!(out.lossy.len(), 1, "{:?}", out.lossy);
    assert_eq!(out.lossy[0].track, Some(0));
    assert_eq!(out.lossy[0].segment, Some(5));
    assert_eq!(out.lossy[0].kind, LossyKind::Adjustment);
    let warning = out.lossy[0].to_string();
    assert!(
        warning.contains("adjustment #5 not exported (left as gap)"),
        "{warning}"
    );
    let parsed = crate::otio::parse(&out.json).expect("parse");
    assert_eq!(parsed.tracks[0].items.len(), 2);
    assert!(matches!(parsed.tracks[0].items[1], crate::otio::OtioItem::Gap(d) if d == seconds(2)));
    let strict = export(&p, 1, Path::new("/"), &OtioExportOptions { strict: true })
        .expect_err("strict refuses adjustment gaps");
    assert_eq!(strict, OtioExportError::Lossy(out.lossy));
}

#[test]
fn sequence_selection_missing_sequence_and_missing_fps_are_typed() {
    let mut p = fixture(seconds(30));
    let second = p
        .add_sequence("Vertical", Some(seconds(24)), None)
        .expect("second sequence");
    p.sequence_mut(second).unwrap().timeline.tracks[0].segments =
        vec![Segment::Clip(Clip::new(1, 1, seconds(0), seconds(1)))];
    let out = export(&p, second, Path::new("/"), &OtioExportOptions::default()).unwrap();
    let doc: Value = serde_json::from_str(&out.json).unwrap();
    assert_eq!(doc["name"], "Vertical");
    assert_eq!(p.active_id(), 1, "selecting a sequence does not mutate it");
    assert_eq!(
        export(&p, 99, Path::new("/"), &OtioExportOptions::default()),
        Err(OtioExportError::SequenceNotFound(99))
    );
    let empty = Project::new();
    assert_eq!(
        export(
            &empty,
            empty.active_id(),
            Path::new("/"),
            &OtioExportOptions::default()
        ),
        Err(OtioExportError::NoFps(empty.active_id()))
    );
}

#[test]
fn every_effect_kind_reports_its_lossy_label() {
    let at = seconds(1);
    let keyed_crop = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![CropKey::of(
            seconds(0),
            10.0,
            0.0,
            50.0,
            100.0,
            Ease::Linear,
        )],
        origin: seconds(0),
    };
    let keyed_scale = Effect::Scale {
        w: 100.0,
        h: 100.0,
        keys: vec![Keyframe::new(
            at,
            Ease::Linear,
            ScaleParams { w: 50.0, h: 50.0 },
        )],
        origin: seconds(0),
    };
    let keyed_offset = Effect::Offset {
        x: 0.0,
        y: 0.0,
        keys: vec![Keyframe::new(
            at,
            Ease::Linear,
            OffsetParams { x: 5.0, y: 5.0 },
        )],
        origin: seconds(0),
    };
    let keyed_eq = Effect::Eq {
        brightness: 0.0,
        contrast: 1.0,
        saturation: 1.0,
        keys: vec![Keyframe::new(
            at,
            Ease::Linear,
            EqParams {
                brightness: 0.2,
                contrast: 1.0,
                saturation: 1.0,
                temperature: 6500.0,
                tint: 0.0,
                highlights: 0.0,
                shadows: 0.0,
            },
        )],
        origin: seconds(0),
        temperature: 6500.0,
        tint: 0.0,
        highlights: 0.0,
        shadows: 0.0,
    };
    let keyed_lut = Effect::Lut {
        path: "a.cube".into(),
        keys: vec![Keyframe::new(
            at,
            Ease::Linear,
            LutParams {
                path: "b.cube".into(),
            },
        )],
        origin: seconds(0),
    };
    let keyed_matte = Effect::Matte {
        x: 10.0,
        y: 10.0,
        w: 80.0,
        h: 80.0,
        feather: 10.0,
        keys: vec![Keyframe::new(
            at,
            Ease::Linear,
            MatteParams {
                x: 20.0,
                y: 20.0,
                w: 60.0,
                h: 60.0,
                feather: 5.0,
            },
        )],
        origin: seconds(0),
    };
    let cases = [
        (Effect::crop(0.0, 0.0, 50.0, 50.0), "crop", false),
        (keyed_crop, "crop", true),
        (Effect::scale(50.0, 50.0), "scale", false),
        (keyed_scale, "scale", true),
        (Effect::offset(0.0, 0.0), "offset", false),
        (keyed_offset, "offset", true),
        (Effect::eq(0.0, 1.0, 1.0), "eq", false),
        (keyed_eq, "eq", true),
        (Effect::lut("a.cube".into()), "lut", false),
        (keyed_lut, "lut", true),
        (Effect::matte(10.0, 10.0, 80.0, 80.0, 10.0), "matte", false),
        (keyed_matte, "matte", true),
    ];
    // Silence unused alias warnings when keyframe aliases are imported for docs.
    let _: Option<ScaleKey> = None;
    let _: Option<OffsetKey> = None;
    let _: Option<EqKey> = None;
    let _: Option<LutKey> = None;
    let _: Option<MatteKey> = None;
    for (effect, kind, keyed) in cases {
        assert_eq!(
            effect_lossy(&effect),
            LossyKind::Effect { kind, keyed },
            "{effect:?}"
        );
    }
}

#[test]
fn sequence_point_markers_map_while_notes_expectations_and_range_markers_stay_nile_only() {
    let mut p = fixture(seconds(30));
    let provenance = Provenance {
        actor: Actor::Human,
        at: 0,
    };
    p.annotations.push(Annotation {
        id: 1,
        sequence: 1,
        kind: AnnotationKind::Note {
            text: "nile-only review note".into(),
        },
        anchor: Anchor::Source {
            source: SourceRef::Asset { id: 1 },
            time: seconds(0),
        },
        provenance: provenance.clone(),
        status: AnnotationStatus::Open,
    });
    p.annotations.push(Annotation {
        id: 2,
        sequence: 1,
        kind: AnnotationKind::Expectation {
            expect: crate::expect::Expectation::WorkInFrame { margin_pct: 5.0 },
        },
        anchor: Anchor::Timeline {
            start: crate::annotation::ClipPoint {
                clip: 1,
                source: seconds(2),
            },
            end: crate::annotation::ClipPoint {
                clip: 1,
                source: seconds(2),
            },
        },
        provenance: provenance.clone(),
        status: AnnotationStatus::Open,
    });
    p.annotations.push(Annotation {
        id: 3,
        sequence: 1,
        kind: AnnotationKind::Marker {
            text: Some("Chapter 1".into()),
        },
        anchor: Anchor::Sequence { time: seconds(2) },
        provenance: provenance.clone(),
        status: AnnotationStatus::Open,
    });
    p.annotations.push(Annotation {
        id: 4,
        sequence: 1,
        kind: AnnotationKind::Marker { text: None },
        anchor: Anchor::Sequence {
            time: Seconds::new(7, 2),
        },
        provenance: provenance.clone(),
        status: AnnotationStatus::Open,
    });
    p.annotations.push(Annotation {
        id: 5,
        sequence: 1,
        kind: AnnotationKind::Marker {
            text: Some("Range".into()),
        },
        anchor: Anchor::Timeline {
            start: crate::annotation::ClipPoint {
                clip: 1,
                source: seconds(2),
            },
            end: crate::annotation::ClipPoint {
                clip: 1,
                source: seconds(3),
            },
        },
        provenance,
        status: AnnotationStatus::Open,
    });
    let out = export(&p, 1, Path::new("/project"), &OtioExportOptions::default()).expect("export");
    assert_eq!(out.lossy.len(), 1, "{:?}", out.lossy);
    assert_eq!(
        out.lossy[0],
        LossyFeature {
            track: None,
            segment: Some(5),
            kind: LossyKind::Marker,
        }
    );
    assert!(out.lossy[0].to_string().contains("marker annotation #5"));
    assert!(!out.json.contains("nile-only review note"));
    assert!(!out.json.contains("work_in_frame"));
    let doc: Value = serde_json::from_str(&out.json).unwrap();
    let markers = doc["tracks"]["markers"].as_array().expect("stack markers");
    assert_eq!(markers.len(), 2);
    assert_eq!(markers[0]["OTIO_SCHEMA"], "Marker.2");
    assert_eq!(markers[0]["name"], "Chapter 1");
    assert_eq!(markers[0]["color"], "BLUE");
    assert_eq!(markers[0]["marked_range"]["start_time"]["rate"], 30.0);
    assert_eq!(markers[0]["marked_range"]["start_time"]["value"], 60);
    assert_eq!(markers[0]["marked_range"]["duration"]["value"], 0);
    assert_eq!(markers[1]["name"], "");
    assert_eq!(markers[1]["marked_range"]["start_time"]["value"], 105);
    assert_eq!(markers[1]["marked_range"]["duration"]["value"], 0);
    let strict = export(
        &p,
        1,
        Path::new("/project"),
        &OtioExportOptions { strict: true },
    )
    .expect_err("strict refuses the range marker");
    assert_eq!(strict, OtioExportError::Lossy(out.lossy));
}

#[test]
fn speed_round_trips_with_timeline_duration_and_media_span() {
    for speed in [Seconds::new(1, 2), seconds(2)] {
        let mut p = Project::new();
        p.fps = Some(seconds(30));
        let (asset, _) = p
            .add_asset("/media/clip.mp4".into(), probe_report("5"))
            .expect("asset");
        // 4 s of media starting at 1 s: the timeline span is 4 s / speed.
        let mut clip = Clip::new(1, asset, seconds(1), seconds(5));
        clip.speed = speed;
        p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(clip)];
        let out = export(&p, 1, Path::new("/"), &OtioExportOptions::default()).expect("export");
        assert!(out.lossy.is_empty(), "{:?}", out.lossy);
        let doc: Value = serde_json::from_str(&out.json).unwrap();
        let clip_json = &doc["tracks"]["children"][0]["children"][0];
        let expected_frames = (seconds(4) / speed) * seconds(30);
        assert_eq!(
            clip_json["source_range"]["start_time"]["value"].as_f64(),
            Some(30.0),
            "source in-point stays in media seconds at the sequence rate"
        );
        assert_eq!(
            clip_json["source_range"]["duration"]["value"]
                .as_f64()
                .unwrap(),
            crate::time::secs_f64(&expected_frames),
            "OTIO and Resolve treat source_range.duration as the timeline span"
        );
        assert_eq!(
            clip_json["media_references"]["DEFAULT_MEDIA"]["available_range"]["duration"]["value"]
                .as_f64(),
            Some(150.0),
            "available range stays the media length even for slow clips"
        );
        assert_eq!(
            clip_json["effects"][0]["OTIO_SCHEMA"], "LinearTimeWarp.1",
            "speed is a standard timewarp: {clip_json}"
        );
        assert_eq!(
            clip_json["effects"][0]["time_scalar"].as_f64(),
            Some(crate::time::secs_f64(&speed))
        );
        let parsed = crate::otio::parse(&out.json).expect("parse speed");
        match &parsed.tracks[0].items[0] {
            crate::otio::OtioItem::Clip(c) => assert_eq!(c.speed, speed),
            other => panic!("expected clip, got {other:?}"),
        }
        assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
        let built = crate::otio::build(&parsed, &|path| {
            (path == Path::new("/media/clip.mp4")).then_some(asset)
        })
        .expect("build speed");
        assert_eq!(built, p.timeline);
    }
}

#[test]
fn offline_and_very_long_timelines_export_without_probing_media() {
    // A missing media file is still a valid offline Resolve reference.
    let mut p = Project::new();
    p.fps = Some(seconds(24));
    let (offline, _) = p
        .add_asset("/missing/offline clip.mp4".into(), probe_report("4"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments =
        vec![Segment::Clip(Clip::new(1, offline, seconds(0), seconds(2)))];
    let out = export(&p, 1, Path::new("/"), &OtioExportOptions::default()).expect("offline");
    let doc: Value = serde_json::from_str(&out.json).unwrap();
    assert_eq!(
        doc["tracks"]["children"][0]["children"][0]["media_references"]["DEFAULT_MEDIA"]["target_url"],
        "file:///missing/offline clip.mp4"
    );

    // A multi-hour clip stays exact frame counts (10 h @ 30 fps).
    let mut p = Project::new();
    p.fps = Some(seconds(30));
    let (asset, _) = p
        .add_asset("/media/long.mp4".into(), probe_report("36000"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
        1,
        asset,
        seconds(0),
        seconds(36000),
    ))];
    let out = export(&p, 1, Path::new("/"), &OtioExportOptions::default()).expect("long");
    let doc: Value = serde_json::from_str(&out.json).unwrap();
    assert_eq!(
        doc["tracks"]["children"][0]["children"][0]["source_range"]["duration"]["value"],
        1_080_000
    );
    let parsed = crate::otio::parse(&out.json).expect("parse long");
    let built = crate::otio::build(&parsed, &|path| {
        (path == Path::new("/media/long.mp4")).then_some(asset)
    })
    .expect("build long");
    assert_eq!(built, p.timeline);
}

#[test]
fn media_start_timecode_offsets_source_and_available_ranges_and_round_trips() {
    let origin = Seconds::new(988_316, 24); // 11:26:19:20 at 24 fps
    let mut p = Project::new();
    p.fps = Some(seconds(24));
    let (asset, _) = p
        .add_asset("/media/cam.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments =
        vec![Segment::Clip(Clip::new(1, asset, seconds(1), seconds(4)))];
    let mut origins = MediaOrigins::new();
    origins.insert(asset, origin);
    let out = export_with_origins(
        &p,
        1,
        Path::new("/"),
        &OtioExportOptions::default(),
        &origins,
    )
    .expect("export");
    let doc: Value = serde_json::from_str(&out.json).unwrap();
    let clip = &doc["tracks"]["children"][0]["children"][0];
    assert_eq!(clip["source_range"]["start_time"]["value"], 988_340);
    assert_eq!(clip["source_range"]["duration"]["value"], 72);
    let available = &clip["media_references"]["DEFAULT_MEDIA"]["available_range"];
    assert_eq!(available["start_time"]["value"], 988_316);
    assert_eq!(available["duration"]["value"], 240);
    let parsed = crate::otio::parse(&out.json).expect("parse timecoded export");
    let built = crate::otio::build(&parsed, &|path| {
        (path == Path::new("/media/cam.mp4")).then_some(asset)
    })
    .expect("build timecoded export");
    assert_eq!(built, p.timeline, "the origin splits out on re-import");

    // The same media timecode converted to a 30 fps sequence is still an
    // exact whole frame count (988316 @ 24 = 1,235,395 @ 30).
    p.fps = Some(seconds(30));
    let out = export_with_origins(
        &p,
        1,
        Path::new("/"),
        &OtioExportOptions::default(),
        &origins,
    )
    .expect("export 30 fps");
    let doc: Value = serde_json::from_str(&out.json).unwrap();
    let clip = &doc["tracks"]["children"][0]["children"][0];
    assert_eq!(clip["source_range"]["start_time"]["value"], 1_235_425);
    assert_eq!(clip["source_range"]["duration"]["value"], 90);
    let available = &clip["media_references"]["DEFAULT_MEDIA"]["available_range"];
    assert_eq!(available["start_time"]["value"], 1_235_395);
    assert_eq!(available["duration"]["value"], 300);
    let parsed = crate::otio::parse(&out.json).expect("parse 30 fps timecode");
    let built = crate::otio::build(&parsed, &|path| {
        (path == Path::new("/media/cam.mp4")).then_some(asset)
    })
    .expect("build 30 fps timecode");
    assert_eq!(built, p.timeline);

    // A 25 fps sequence does not divide the 24 fps timecode into whole
    // sequence frames: the start stays an exact fractional RationalTime and
    // still round-trips.
    p.fps = Some(seconds(25));
    let out = export_with_origins(
        &p,
        1,
        Path::new("/"),
        &OtioExportOptions::default(),
        &origins,
    )
    .expect("export 25 fps");
    let doc: Value = serde_json::from_str(&out.json).unwrap();
    let clip = &doc["tracks"]["children"][0]["children"][0];
    let source_start = clip["source_range"]["start_time"]["value"]
        .as_f64()
        .unwrap();
    assert!(
        (source_start - 1_029_520.833_333_333_4).abs() < 1e-6,
        "fractional source start: {source_start}"
    );
    assert_eq!(clip["source_range"]["duration"]["value"], 75);
    let available = &clip["media_references"]["DEFAULT_MEDIA"]["available_range"];
    let available_start = available["start_time"]["value"].as_f64().unwrap();
    assert!(
        (available_start - 1_029_495.833_333_333_4).abs() < 1e-6,
        "fractional available start: {available_start}"
    );
    assert_eq!(available["duration"]["value"], 250);
    let parsed = crate::otio::parse(&out.json).expect("parse 25 fps timecode");
    let built = crate::otio::build(&parsed, &|path| {
        (path == Path::new("/media/cam.mp4")).then_some(asset)
    })
    .expect("build 25 fps timecode");
    assert_eq!(built, p.timeline);
}

#[test]
fn mixed_rate_media_uses_the_sequence_reference_rate() {
    let mut p = Project::new();
    p.fps = Some(seconds(24));
    let (asset, _) = p
        .add_asset(
            "/media/cam30.mp4".into(),
            crate::testing::Probe::new()
                .duration("4")
                .rate("30/1")
                .build(),
        )
        .expect("asset");
    assert_eq!(p.media[0].fps(), Some(seconds(30)));
    p.timeline.video_track_mut().unwrap().segments =
        vec![Segment::Clip(Clip::new(1, asset, seconds(0), seconds(1)))];
    let out = export(&p, 1, Path::new("/"), &OtioExportOptions::default()).expect("export");
    let doc: Value = serde_json::from_str(&out.json).unwrap();
    let clip = &doc["tracks"]["children"][0]["children"][0];
    assert_eq!(clip["source_range"]["start_time"]["rate"], 24.0);
    assert_eq!(clip["source_range"]["duration"]["rate"], 24.0);
    assert_eq!(
        clip["media_references"]["DEFAULT_MEDIA"]["available_range"]["duration"]["rate"],
        24.0
    );
    let parsed = crate::otio::parse(&out.json).expect("parse mixed rates");
    assert_eq!(parsed.fps, seconds(24));
    let built = crate::otio::build(&parsed, &|path| {
        (path == Path::new("/media/cam30.mp4")).then_some(asset)
    })
    .expect("build mixed rates");
    assert_eq!(built, p.timeline);
}
