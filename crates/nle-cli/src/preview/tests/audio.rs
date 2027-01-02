use super::*;
use std::process::Command;

use nle_core::VideoSettings;
use nle_core::timeline::{Clip as TimelineClip, Gap as TimelineGap, Segment as TimelineSegment};

#[test]
fn a_continuous_audio_master_is_cached() {
    let dir = tempfile::tempdir().unwrap();
    let media = dir.path().join("audio-source.mp4");
    let status = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=320x240:r=30:d=1",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=1",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
        ])
        .arg(&media)
        .status()
        .unwrap();
    assert!(status.success(), "generate test media");

    let probe = nle_ffmpeg::probe(&media).unwrap();
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    let (asset, _) = p.add_asset(media, probe).expect("asset");
    p.timeline.tracks[0].segments = vec![
        TimelineSegment::Clip(TimelineClip {
            id: 1,
            asset,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(1),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::new(1, 2),
        }),
    ];
    let project_path = dir.path().join("nile.json");
    let build = build_composite_preview_with(&p, &project_path, &mut |_, _, _| {}).unwrap();
    let audio = build.audio.expect("audio master");
    assert!(audio.is_file(), "{}", audio.display());
    assert!(nle_ffmpeg::probe(&audio).unwrap().has_audio());
    // The master's name is its versioned key, so a filter-graph bump
    // orphans this render instead of serving stale audio.
    let key = audio_hash(&p);
    assert_eq!(
        audio
            .file_name()
            .and_then(|s| s.to_str())
            .map(str::to_owned),
        Some(format!("{key:016x}.m4a")),
        "the master's name is its key"
    );
    assert_eq!(
        key,
        audio_hash_for(&p, AUDIO_PREVIEW_VERSION),
        "audio_hash uses the constant"
    );
    assert_ne!(
        key,
        audio_hash_for(&p, AUDIO_PREVIEW_VERSION + 1),
        "the preview version is part of the key"
    );
    let again = build_composite_preview_with(&p, &project_path, &mut |_, _, _| {}).unwrap();
    assert_eq!(again.audio, Some(audio), "the master is cached");

    // A clean cut has no seam to hide, so the EDL's own audio is enough —
    // until audio post shapes the whole programme, which needs the master.
    p.timeline.tracks[0]
        .segments
        .retain(|seg| !matches!(seg, TimelineSegment::Gap { .. }));
    let clean = build_composite_preview_with(&p, &project_path, &mut |_, _, _| {}).unwrap();
    assert!(clean.audio.is_none(), "no seam and no audio post");
    p.audio.normalize = true;
    let post = build_composite_preview_with(&p, &project_path, &mut |_, _, _| {}).unwrap();
    assert!(
        post.audio.is_some_and(|path| path.is_file()),
        "an active audio setting needs the continuous master"
    );

    // The TUI always passes a scope; a short timeline keeps the master there
    // too, so a hard cut between proxies has no AAC-priming seam.
    let scoped = build_composite_preview_windowed_len(
        &p,
        &project_path,
        Seconds::from_integer(0),
        Seconds::from_integer(1),
        Some((Seconds::from_integer(0), Seconds::from_integer(1))),
        None,
        &mut |_, _, _| {},
        &mut |_, _| {},
    )
    .unwrap();
    assert!(
        scoped.audio.is_some_and(|path| path.is_file()),
        "a short scoped build carries the continuous master"
    );
}

#[test]
fn the_audio_master_is_only_attached_to_a_short_scoped_build() {
    let scope = Some((Seconds::from_integer(0), Seconds::from_integer(30)));
    assert!(
        use_audio_master(scope, Seconds::from_integer(48)),
        "a short show can afford the master"
    );
    assert!(
        !use_audio_master(scope, Seconds::from_integer(601)),
        "a long show keeps the per-segment fallback"
    );
    assert!(
        use_audio_master(None, Seconds::from_integer(601)),
        "the full build always keeps the master"
    );
}

#[test]
fn the_audio_master_key_includes_the_audio_source() {
    let mut p = Project::new();
    let mix = audio_hash(&p);
    p.audio_source = nle_core::AudioSource::Tracks;
    assert_ne!(
        mix,
        audio_hash(&p),
        "the master changes when camera audio is silenced"
    );
}

// The master graph reads the asset's probe (does it carry audio?), so the key
// must move when that probe changes, like the proxy key does.
#[test]
fn the_audio_master_key_tracks_the_asset_probe() {
    let mut p = Project::new();
    p.media.push(nle_core::project::Asset {
        id: 1,
        path: "/media/red.mp4".into(),
        probe: probe_report("4"),
    });
    let before = audio_hash(&p);
    p.media[0].probe.streams.clear();
    assert_ne!(
        audio_hash(&p),
        before,
        "a probe change invalidates the audio master"
    );
}

#[test]
fn audio_hash_tracks_a_dip_color() {
    let secs = Seconds::from_integer;
    let mut p = Project::new();
    p.fps = Some(secs(30));
    let with_dip = |color| {
        let mut q = p.clone();
        q.timeline.tracks[0].segments = vec![TimelineSegment::Transition(
            nle_core::timeline::Transition {
                id: 1,
                dur: secs(1),
                kind: nle_core::TransitionKind::Dip { color },
                a: nle_core::timeline::TransitionSource::Black,
                b: nle_core::timeline::TransitionSource::Black,
            },
        )];
        audio_hash(&q)
    };
    let white = with_dip(nle_core::timeline::Rgb::WHITE);
    assert_eq!(white, with_dip(nle_core::timeline::Rgb::WHITE), "stable");
    assert_ne!(
        white,
        with_dip(nle_core::timeline::Rgb::BLACK),
        "the dip color is part of the audio master key"
    );
}

#[test]
fn audio_hash_tracks_settings_and_ignores_clip_ids_and_splits() {
    let secs = Seconds::from_integer;
    let mut p = Project::new();
    p.fps = Some(secs(30));
    let base = audio_hash(&p);
    let mut normalize = p.clone();
    normalize.audio.normalize = true;
    assert_ne!(audio_hash(&normalize), base, "normalize changes the key");
    let mut fades = p.clone();
    fades.audio.fade_in = secs(1);
    assert_ne!(audio_hash(&fades), base, "fades change the key");

    let (asset, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("4"))
        .expect("asset");
    p.timeline.tracks[0].segments = vec![TimelineSegment::Clip(TimelineClip {
        id: 1,
        asset,
        asset_in: secs(0),
        asset_out: secs(2),
        speed: secs(1),
        effects: Vec::new(),
        link: None,
    })];
    let whole = audio_hash(&p);
    let mut split = p.clone();
    split.timeline.tracks[0].segments = vec![
        TimelineSegment::Clip(TimelineClip {
            id: 7,
            asset,
            asset_in: secs(0),
            asset_out: secs(1),
            speed: secs(1),
            effects: Vec::new(),
            link: None,
        }),
        TimelineSegment::Clip(TimelineClip {
            id: 8,
            asset,
            asset_in: secs(1),
            asset_out: secs(2),
            speed: secs(1),
            effects: Vec::new(),
            link: None,
        }),
    ];
    assert_eq!(
        audio_hash(&split),
        whole,
        "clip ids and an adjacent 1x split do not change the master"
    );
}

#[test]
fn audio_master_mixes_nested_child_audio_and_tracks_child_edits() {
    let secs = Seconds::from_integer;
    let dir = tempfile::tempdir().unwrap();
    let media = dir.path().join("nested-audio-source.mp4");
    let status = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=320x240:r=30:d=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
        ])
        .arg(&media)
        .status()
        .unwrap();
    assert!(status.success(), "generate nested audio media");
    let probe = nle_ffmpeg::probe(&media).unwrap();
    let mut p = Project::new();
    p.fps = Some(secs(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    let (asset, _) = p.add_asset(media, probe).expect("asset");
    let child = p
        .add_sequence("Child", p.fps, p.video.clone())
        .expect("child sequence");
    let video = TimelineSegment::Clip(TimelineClip {
        id: 1,
        asset,
        asset_in: secs(0),
        asset_out: secs(1),
        speed: secs(1),
        effects: Vec::new(),
        link: None,
    });
    let audio = TimelineSegment::Clip(TimelineClip {
        id: 2,
        asset,
        asset_in: secs(0),
        asset_out: secs(1),
        speed: secs(1),
        effects: Vec::new(),
        link: None,
    });
    p.sequence_mut(child).unwrap().timeline.tracks = vec![
        nle_core::timeline::Track::with_segments(nle_core::timeline::TrackKind::Video, vec![video]),
        nle_core::timeline::Track::with_segments(nle_core::timeline::TrackKind::Audio, vec![audio]),
    ];
    p.timeline.tracks[0].segments = vec![TimelineSegment::Sequence(
        nle_core::timeline::NestedSequence::new(1, child, secs(0), secs(1)),
    )];
    let project_path = dir.path().join("nile.json");
    let hash = audio_hash(&p);
    let first = ensure_audio_master(&p, &project_path)
        .expect("nested audio master")
        .expect("audio master path");
    assert!(first.is_file(), "{}", first.display());
    assert!(nle_ffmpeg::probe(&first).unwrap().has_audio());
    assert_eq!(
        first.file_name().and_then(|s| s.to_str()),
        Some(format!("{hash:016x}.m4a")).as_deref(),
        "the nested master's name is its child-aware key"
    );

    // Editing the child's audio clip source span must invalidate the master.
    if let TimelineSegment::Clip(c) =
        &mut p.sequence_mut(child).unwrap().timeline.tracks[1].segments[0]
    {
        c.asset_in = secs(1);
        c.asset_out = secs(2);
    }
    let edited = audio_hash(&p);
    assert_ne!(edited, hash, "editing nested child audio changes the key");
    let second = ensure_audio_master(&p, &project_path)
        .expect("edited nested audio master")
        .expect("audio master path");
    assert_ne!(second, first, "the old master is not reused");
    assert!(second.is_file(), "{}", second.display());
    assert!(nle_ffmpeg::probe(&second).unwrap().has_audio());
}

#[test]
fn audio_master_nested_flatten_refusal_is_typed() {
    let secs = Seconds::from_integer;
    let mut p = Project::new();
    p.fps = Some(secs(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    let video = p.video.clone();
    let child = p
        .add_sequence("Child", Some(secs(24)), video)
        .expect("child sequence");
    p.sequence_mut(child).unwrap().timeline.tracks =
        vec![nle_core::timeline::Track::with_segments(
            nle_core::timeline::TrackKind::Video,
            vec![TimelineSegment::Clip(TimelineClip {
                id: 1,
                asset: 1,
                asset_in: secs(0),
                asset_out: secs(1),
                speed: secs(1),
                effects: Vec::new(),
                link: None,
            })],
        )];
    p.timeline.tracks[0].segments = vec![TimelineSegment::Sequence(
        nle_core::timeline::NestedSequence::new(1, child, secs(0), secs(1)),
    )];
    let dir = tempfile::tempdir().unwrap();
    let project_path = dir.path().join("nile.json");
    assert!(matches!(
        ensure_audio_master(&p, &project_path),
        Err(PreviewError::Flatten(
            nle_core::FlattenError::SettingsMismatch {
                sequence,
                field: "fps",
            }
        )) if sequence == child
    ));
    assert!(
        !preview_audio_cache_dir(&project_path).exists(),
        "a refused nested master creates no audio cache directory"
    );
}
