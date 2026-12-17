use super::*;
use crate::project::Project;
use crate::testing::probe_report;
use crate::time::Seconds;
use crate::timeline::{
    Clip, CropKey, Ease, Effect, Gap, Segment, TextSegment, TextStyle, TrackKind, Transition,
    TransitionKind, TransitionSource,
};
use serde_json::Value;

fn seconds(n: i64) -> Seconds {
    Seconds::from_integer(n)
}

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
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Gap(Gap {
            duration: seconds(1),
        }),
        Segment::Clip(Clip::new(1, a, seconds(1), seconds(4))),
        Segment::Gap(Gap {
            duration: seconds(1),
        }),
        Segment::Clip(Clip::new(2, b, seconds(2), seconds(5))),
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

    // URL encoding for the space in the asset filename.
    assert_eq!(
        children[1]["media_references"]["DEFAULT_MEDIA"]["target_url"],
        "file:///media/cam%20a.mp4"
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
    assert_eq!(url, "file:///project%20dir/sub/clip%20one.mp4");
    let parsed = crate::otio::parse(&out.json).unwrap();
    match &parsed.tracks[0].items[0] {
        crate::otio::OtioItem::Clip(c) => {
            assert_eq!(c.path, Path::new("/project dir/sub/clip one.mp4"));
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
        },
        b: TransitionSource::Black,
    });
    p.timeline.tracks[0].segments = vec![Segment::Clip(fast), text, transition];
    p.timeline.tracks[1].segments.clear();
    let default = export(&p, 1, Path::new("/"), &OtioExportOptions::default())
        .expect("lossy export still writes");
    assert_eq!(default.lossy.len(), 5, "{:?}", default.lossy);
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
    assert!(matches!(kinds[2], LossyKind::Speed { .. }));
    assert!(matches!(kinds[3], LossyKind::Text));
    assert!(matches!(kinds[4], LossyKind::Transition));
    assert_eq!(default.lossy[0].track, 0);
    assert_eq!(default.lossy[0].segment, Some(2));
    assert_eq!(default.lossy[2].segment, Some(2));
    assert_eq!(default.lossy[3].segment, Some(7));
    assert_eq!(default.lossy[4].segment, Some(8));
    let warnings: Vec<String> = default.lossy.iter().map(ToString::to_string).collect();
    assert!(warnings[0].contains("effect crop (keyed)"), "{warnings:?}");
    assert!(warnings[2].contains("speed 2×"), "{warnings:?}");
    assert!(warnings[3].contains("text #7"), "{warnings:?}");
    assert!(warnings[4].contains("transition #8"), "{warnings:?}");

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
