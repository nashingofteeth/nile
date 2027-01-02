//! Nested-sequence preview planning: flatten-based EDL/proxy windows,
//! readiness ranges and typed flatten refusals.

use super::*;
use std::path::Path;

use crate::preview::windows::{UnitKind, plan};

use nle_core::timeline::{
    Clip as TimelineClip, Effect, NestedSequence, Track, TrackKind, Transition, TransitionKind,
    TransitionSource,
};
use nle_core::{FlattenError, VideoSettings};

fn secs(n: i64) -> Seconds {
    Seconds::from_integer(n)
}

fn clip(id: u32, asset: u32, start: i64, end: i64) -> TimelineSegment {
    TimelineSegment::Clip(TimelineClip {
        id,
        asset,
        asset_in: secs(start),
        asset_out: secs(end),
        speed: secs(1),
        effects: Vec::new(),
        link: None,
    })
}

fn effect_clip(id: u32, asset: u32, start: i64, end: i64) -> TimelineSegment {
    let mut seg = clip(id, asset, start, end);
    if let TimelineSegment::Clip(c) = &mut seg {
        c.effects = vec![Effect::eq(0.1, 1.0, 1.0)];
    }
    seg
}

fn video_project(asset_name: &str, probe: nle_core::RawProbe) -> Project {
    let mut p = Project::new();
    p.fps = Some(secs(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    p.add_asset(asset_name.into(), probe).expect("asset");
    p
}

fn child(p: &mut Project, name: &str, tracks: Vec<Track>) -> u32 {
    let fps = p.fps;
    let video = p.video.clone();
    let id = p.add_sequence(name, fps, video).expect("child sequence");
    p.sequence_mut(id).expect("child").timeline.tracks = tracks;
    id
}

fn video_track(segments: Vec<TimelineSegment>) -> Track {
    Track::with_segments(TrackKind::Video, segments)
}

fn audio_track(segments: Vec<TimelineSegment>) -> Track {
    Track::with_segments(TrackKind::Audio, segments)
}

fn nested(id: u32, target: u32, start: Seconds, end: Seconds) -> TimelineSegment {
    TimelineSegment::Sequence(NestedSequence::new(id, target, start, end))
}

fn write_media(dir: &Path, name: &str, seconds: &str) -> std::path::PathBuf {
    use std::process::Command;
    let path = dir.join(name);
    let source = format!("color=c=red:s=320x240:d={seconds}:r=30");
    let status = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            &source,
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-an",
        ])
        .arg(&path)
        .status()
        .expect("spawn ffmpeg");
    assert!(status.success(), "generate {name}");
    path
}

fn transition(id: u32, asset: u32) -> TimelineSegment {
    TimelineSegment::Transition(Transition {
        id,
        dur: secs(1),
        kind: TransitionKind::Dissolve,
        a: TransitionSource::Clip {
            asset,
            src_in: secs(2),
            src_out: secs(3),
            effects: Vec::new(),
            owner: None,
        },
        b: TransitionSource::Clip {
            asset,
            src_in: secs(1),
            src_out: secs(2),
            effects: Vec::new(),
            owner: None,
        },
    })
}

fn full_fade_owner(asset: u32) -> TimelineSegment {
    TimelineSegment::Transition(Transition {
        id: 2,
        dur: secs(1),
        kind: TransitionKind::Dissolve,
        a: TransitionSource::Clip {
            asset,
            src_in: secs(0),
            src_out: secs(1),
            effects: Vec::new(),
            owner: Some(5),
        },
        b: TransitionSource::Black,
    })
}

#[test]
fn nested_raw_child_window_serves_trimmed_edl_without_proxy() {
    let mut p = video_project("/media/red.mp4", probe_report("10"));
    let child = child(&mut p, "Child", vec![video_track(vec![clip(1, 1, 0, 3)])]);
    p.timeline.tracks[0].segments = vec![nested(1, child, secs(1), secs(3))];

    // A trimmed nested raw clip flattens to the same EDL window as the
    // equivalent flat slice: source [1,3), length 2.
    let mut flat = p.clone();
    flat.select_sequence(child).unwrap();
    let flat_slice = flat.with_active_timeline(nle_core::Timeline {
        tracks: vec![video_track(vec![clip(1, 1, 1, 3)])],
    });
    let path = Path::new("/tmp/nile-nested-preview-raw.json");
    assert_eq!(
        segments(&p, 0, path).unwrap(),
        segments(&flat_slice, 0, path).unwrap(),
        "nested raw EDL matches the flat slice"
    );
    let segs = segments(&p, 0, path).unwrap();
    assert_eq!(
        segs,
        vec![Segment::Clip {
            path: "/media/red.mp4".into(),
            start: secs(1),
            length: secs(2),
        }],
        "the child clip is trimmed to the nested window"
    );
    assert_eq!(
        composite_segments(&p, path).unwrap(),
        segs,
        "composite planning uses the same raw nested window"
    );
    let edl = build_composite_edl(&p, path).unwrap();
    assert!(edl.starts_with("edl://"), "{edl}");
    assert!(edl.contains("%14%/media/red.mp4,1,2"), "{edl}");
    assert!(
        crate::proxy::proxy_cache_dir(path).read_dir().is_err(),
        "a raw nested window renders no proxy"
    );

    let units = plan(&p, secs(PROXY_WINDOW_SECS)).unwrap();
    assert_eq!(units.len(), 1);
    assert!(
        !units[0].needs_render(),
        "a plain child clip stays a raw EDL window"
    );
    match &units[0].kind {
        UnitKind::Raw { seg, offset } => {
            assert!(matches!(seg, TimelineSegment::Clip(_)));
            assert_eq!(*offset, secs(0));
        }
        _ => panic!("expected a raw unit"),
    }
    assert_eq!(
        units[0].ready_segment(&p).unwrap(),
        Segment::Clip {
            path: "/media/red.mp4".into(),
            start: secs(1),
            length: secs(2),
        }
    );

    // The raw window is announced ready for its whole range before any render.
    let mut ready = Vec::new();
    let build = build_composite_preview_windowed_len(
        &p,
        path,
        secs(1),
        secs(1),
        Some((secs(0), secs(1))),
        None,
        &mut |_, _, _| {},
        &mut |build, range| ready.push((build.needs_proxy, range)),
    )
    .unwrap();
    assert!(!build.needs_proxy);
    assert_eq!(ready, vec![(false, (secs(0), secs(2)))]);
    assert!(
        build.url.contains("%14%/media/red.mp4,1,2"),
        "{}",
        build.url
    );
}

#[test]
fn nested_effect_windows_render_proxies_and_report_readiness_ranges() {
    let dir = tempfile::tempdir().expect("tempdir");
    let media = write_media(dir.path(), "nested-effect.mp4", "3");
    let probe = nle_ffmpeg::probe(&media).expect("probe");
    let mut p = video_project("/media/unused.mp4", probe);
    p.media[0].path = media;
    let child = child(
        &mut p,
        "Child",
        vec![video_track(vec![effect_clip(1, 1, 0, 3)])],
    );
    p.timeline.tracks[0].segments = vec![nested(1, child, secs(0), secs(3))];
    let project_path = dir.path().join("nile.json");

    let mut readies = Vec::new();
    let full = build_composite_preview_windowed_len(
        &p,
        &project_path,
        Seconds::new(3, 2),
        secs(1),
        None,
        None,
        &mut |_, _, _| {},
        &mut |build, range| readies.push((range, build.url)),
    )
    .expect("nested windowed build");
    assert_eq!(
        readies.iter().map(|(range, _)| *range).collect::<Vec<_>>(),
        vec![(secs(1), secs(2)), (secs(0), secs(1)), (secs(2), secs(3))],
        "the focus nested window lands first, then the nearest neighbours"
    );
    for (_, url) in &readies {
        assert!(url.contains("/cache/proxy/"), "{url}");
    }
    assert_eq!(
        full.url.matches("/cache/proxy/").count(),
        3,
        "all three nested effect windows are proxies: {}",
        full.url
    );
    assert!(full.needs_proxy, "nested effect content needs proxies");
}

#[test]
fn nested_overlay_audio_and_text_plan_composite_spans() {
    use nle_core::testing::Probe;
    use nle_core::timeline::{TextSegment, TextStyle};

    let probe = Probe::new().duration("10").audio().build();
    let mut p = video_project("/media/red.mp4", probe);
    let child = child(
        &mut p,
        "Child",
        vec![
            video_track(vec![clip(1, 1, 0, 2)]),
            video_track(vec![
                clip(2, 1, 0, 1),
                TimelineSegment::Text(TextSegment {
                    id: 3,
                    duration: secs(1),
                    text: "Nested".into(),
                    style: TextStyle::default(),
                }),
            ]),
            audio_track(vec![clip(4, 1, 0, 2)]),
        ],
    );
    p.timeline.tracks[0].segments = vec![nested(1, child, secs(0), secs(2))];

    let units = plan(&p, secs(PROXY_WINDOW_SECS)).expect("plan");
    let ranges: Vec<(Seconds, Seconds)> = units.iter().map(|u| (u.start, u.end)).collect();
    assert_eq!(ranges, vec![(secs(0), secs(2))]);
    assert!(
        matches!(units[0].kind, UnitKind::Span),
        "nested child audio/overlays force a composite span"
    );
    assert!(units[0].needs_render());
}

#[test]
fn nested_transition_is_atomic_in_the_window_plan() {
    let mut p = video_project("/media/red.mp4", probe_report("10"));
    let child = child(
        &mut p,
        "Child",
        vec![video_track(vec![
            clip(1, 1, 0, 2),
            transition(2, 1),
            clip(3, 1, 2, 4),
        ])],
    );
    p.timeline.tracks[0].segments = vec![nested(1, child, secs(0), secs(5))];

    let units = plan(&p, secs(1)).expect("plan");
    let transition_units: Vec<_> = units
        .iter()
        .filter(|u| {
            matches!(
                &u.kind,
                UnitKind::Proxy {
                    seg: TimelineSegment::Transition(_),
                    ..
                }
            )
        })
        .collect();
    assert_eq!(
        transition_units.len(),
        1,
        "the nested transition is one whole proxy unit"
    );
    assert_eq!(
        (transition_units[0].start, transition_units[0].end),
        (secs(2), secs(3)),
        "the blend occupies its exact flattened window"
    );
    assert!(
        units
            .iter()
            .all(|u| !(u.start > secs(2) && u.start < secs(3))),
        "no window boundary cuts the nested crossfade"
    );
}

#[test]
fn nested_flatten_refusals_are_typed_preview_errors() {
    // Incompatible child sequence settings.
    let mut p = video_project("/media/red.mp4", probe_report("10"));
    let video = p.video.clone();
    let mismatch = p
        .add_sequence("Mismatch", Some(secs(24)), video)
        .expect("child");
    p.sequence_mut(mismatch).unwrap().timeline.tracks = vec![video_track(vec![clip(1, 1, 0, 1)])];
    p.timeline.tracks[0].segments = vec![nested(1, mismatch, secs(0), secs(1))];
    let path = Path::new("/tmp/nile-nested-preview-refusal.json");
    for got in [
        segments(&p, 0, path).map(|_| ()),
        composite_segments(&p, path).map(|_| ()),
        composite_windows(&p).map(|_| ()),
        plan(&p, secs(1)).map(|_| ()),
    ] {
        assert!(
            matches!(
                got,
                Err(PreviewError::Flatten(FlattenError::SettingsMismatch {
                    sequence,
                    field: "fps",
                })) if sequence == mismatch
            ),
            "expected typed settings mismatch, got {got:?}"
        );
    }
    assert!(
        crate::proxy::proxy_cache_dir(path).read_dir().is_err(),
        "a refused nested plan writes no proxy cache"
    );

    // A nested window cutting a child transition is refused typed.
    let mut p = video_project("/media/red.mp4", probe_report("10"));
    let cut_child = child(
        &mut p,
        "Cut",
        vec![video_track(vec![
            clip(1, 1, 0, 2),
            transition(2, 1),
            clip(3, 1, 2, 4),
        ])],
    );
    p.timeline.tracks[0].segments = vec![nested(1, cut_child, secs(1), Seconds::new(5, 2))];
    assert!(matches!(
        composite_windows(&p),
        Err(PreviewError::Flatten(FlattenError::TransitionCut {
            sequence,
            start,
            end,
        })) if sequence == cut_child
            && start == secs(1)
            && end == Seconds::new(5, 2)
    ));

    // Unsafe flattened transition adjacency is refused typed.
    let mut p = video_project("/media/red.mp4", probe_report("10"));
    let adj_child = child(&mut p, "Adj", vec![video_track(vec![clip(1, 1, 0, 2)])]);
    p.timeline.tracks[0].segments =
        vec![full_fade_owner(1), nested(3, adj_child, secs(0), secs(2))];
    assert!(matches!(
        composite_windows(&p),
        Err(PreviewError::Flatten(FlattenError::TransitionAdjacency {
            sequence: 1,
            ..
        }))
    ));

    // Missing and cyclic targets are refused typed instead of panicking.
    let mut p = video_project("/media/red.mp4", probe_report("10"));
    let missing_child = child(
        &mut p,
        "Missing",
        vec![video_track(vec![nested(1, 99, secs(0), secs(1))])],
    );
    p.timeline.tracks[0].segments = vec![nested(1, missing_child, secs(0), secs(1))];
    assert!(matches!(
        composite_windows(&p),
        Err(PreviewError::Flatten(FlattenError::MissingTarget {
            sequence,
            target: 99,
            ..
        })) if sequence == missing_child
    ));

    let mut p = video_project("/media/red.mp4", probe_report("10"));
    let video = p.video.clone();
    let second = p.add_sequence("Second", p.fps, video.clone()).unwrap();
    let third = p.add_sequence("Third", p.fps, video).unwrap();
    p.sequence_mut(second).unwrap().timeline.tracks =
        vec![video_track(vec![nested(1, third, secs(0), secs(1))])];
    p.sequence_mut(third).unwrap().timeline.tracks =
        vec![video_track(vec![nested(1, second, secs(0), secs(1))])];
    p.timeline.tracks[0].segments = vec![nested(1, second, secs(0), secs(1))];
    assert!(matches!(
        composite_windows(&p),
        Err(PreviewError::Flatten(FlattenError::Cycle { path }))
            if path == vec![second, third, second]
    ));
}

#[test]
fn nested_segments_address_original_root_tracks() {
    let mut p = video_project("/media/child-video.mp4", probe_report("10"));
    let _ = p
        .add_asset("/media/child-audio.mp4".into(), probe_report("10"))
        .expect("child audio asset");
    let _ = p
        .add_asset("/media/root-audio.mp4".into(), probe_report("10"))
        .expect("root audio asset");
    let child = child(
        &mut p,
        "Child",
        vec![
            video_track(vec![clip(1, 1, 0, 2)]),
            audio_track(vec![clip(2, 2, 0, 2)]),
        ],
    );
    p.timeline.tracks = vec![
        video_track(vec![nested(1, child, secs(0), secs(2))]),
        audio_track(vec![clip(2, 3, 0, 2)]),
    ];
    let path = Path::new("/tmp/nile-nested-preview-tracks.json");
    assert_eq!(
        segments(&p, 0, path).unwrap(),
        vec![Segment::Clip {
            path: "/media/child-video.mp4".into(),
            start: secs(0),
            length: secs(2),
        }],
        "root video track plays the child base video"
    );
    assert_eq!(
        segments(&p, 1, path).unwrap(),
        vec![Segment::Clip {
            path: "/media/root-audio.mp4".into(),
            start: secs(0),
            length: secs(2),
        }],
        "root track 2 keeps addressing root audio past the child audio extra"
    );
    assert!(matches!(
        segments(&p, 2, path),
        Err(PreviewError::NoVideoTrack)
    ));
}
