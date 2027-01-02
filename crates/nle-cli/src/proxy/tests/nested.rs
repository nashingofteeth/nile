//! Nested-sequence proxy rendering, cache keys and typed flatten refusals.

use super::*;

use nle_core::timeline::{
    Clip, Gap, NestedSequence, Segment, Track, TrackKind, Transition, TransitionKind,
    TransitionSource,
};
use nle_core::{FlattenError, Project, Seconds, VideoSettings};
use std::path::Path;

fn secs(n: i64) -> Seconds {
    Seconds::from_integer(n)
}

fn probe_size(w: u32, h: u32) -> nle_core::RawProbe {
    nle_core::testing::Probe::new().size(w, h).build()
}

fn video_project() -> Project {
    let mut p = Project::new();
    p.fps = Some(secs(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    p.add_asset("/media/red.mp4".into(), probe_size(320, 240))
        .expect("asset");
    p
}

fn clip(id: u32, asset: u32, start: i64, end: i64) -> Segment {
    Segment::Clip(Clip::new(id, asset, secs(start), secs(end)))
}

fn gap(dur: i64) -> Segment {
    Segment::Gap(Gap {
        duration: secs(dur),
    })
}

fn make_child(p: &mut Project, name: &str, tracks: Vec<Track>) -> u32 {
    let fps = p.fps;
    let video = p.video.clone();
    let id = p.add_sequence(name, fps, video).expect("child sequence");
    p.sequence_mut(id).expect("child").timeline.tracks = tracks;
    id
}

fn video_track(segments: Vec<Segment>) -> Track {
    Track::with_segments(TrackKind::Video, segments)
}

fn audio_track(segments: Vec<Segment>) -> Track {
    Track::with_segments(TrackKind::Audio, segments)
}

fn nested(id: u32, target: u32, start: Seconds, end: Seconds) -> Segment {
    Segment::Sequence(NestedSequence::new(id, target, start, end))
}

fn write_media(
    dir: &Path,
    name: &str,
    color: &str,
    seconds: &str,
    audio: bool,
) -> std::path::PathBuf {
    use std::process::Command;
    let path = dir.join(name);
    let source = format!("testsrc2=s=320x240:d={seconds}:r=30");
    let hue = if color == "green" { 120 } else { 0 };
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v", "error", "-y", "-f", "lavfi", "-i", &source]);
    if audio {
        cmd.args([
            "-f",
            "lavfi",
            "-i",
            &format!("sine=frequency=440:duration={seconds}"),
        ]);
    }
    cmd.args(["-vf", &format!("hue=h={hue}")]);
    cmd.args([
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
    ]);
    if audio {
        cmd.args(["-c:a", "aac", "-shortest"]);
    } else {
        cmd.arg("-an");
    }
    let status = cmd.arg(&path).status().expect("spawn ffmpeg");
    assert!(status.success(), "generate {name}");
    path
}

fn media_project(dir: &Path) -> (Project, u32, u32, std::path::PathBuf) {
    let red = write_media(dir, "red.mp4", "red", "2", true);
    let green = write_media(dir, "green.mp4", "green", "2", true);
    let mut p = Project::new();
    p.fps = Some(secs(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    let red_probe = nle_ffmpeg::probe(&red).expect("probe red");
    let green_probe = nle_ffmpeg::probe(&green).expect("probe green");
    let (a, _) = p.add_asset(red, red_probe).expect("red asset");
    let (b, _) = p.add_asset(green, green_probe).expect("green asset");
    (p, a, b, dir.join("nile.json"))
}

/// Maximum absolute difference between two decoded s16le PCM streams.
fn pcm_max_diff(left: &[u8], right: &[u8]) -> u16 {
    assert_eq!(left.len(), right.len(), "PCM length differs");
    assert_eq!(left.len() % 2, 0, "s16le stream has an odd byte count");
    left.chunks_exact(2)
        .zip(right.chunks_exact(2))
        .map(|(a, b)| {
            let a = i16::from_le_bytes([a[0], a[1]]);
            let b = i16::from_le_bytes([b[0], b[1]]);
            a.abs_diff(b)
        })
        .max()
        .unwrap_or(0)
}

/// Compare decoded video/audio and timing metadata of two proxies. Hardware
/// encoders (VideoToolbox on macOS) are not byte-deterministic across separate
/// runs, so parity is checked on frame count, PSNR, timing metadata and decoded
/// PCM instead of container bytes.
fn assert_same_video(left: &Path, right: &Path, label: &str) {
    use std::process::Command;
    let run = |cmd: &mut Command| -> Vec<u8> {
        let out = cmd.output().expect("run ffmpeg/ffprobe");
        assert!(
            out.status.success(),
            "{} failed: {}",
            label,
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    let frames = |path: &Path| -> u64 {
        let mut cmd = Command::new("ffprobe");
        cmd.args([
            "-v",
            "error",
            "-count_frames",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=nb_read_frames",
            "-of",
            "default=nw=1:nk=1",
        ]);
        String::from_utf8_lossy(&run(cmd.arg(path)))
            .trim()
            .parse()
            .expect("frame count")
    };
    let timing = |path: &Path| -> String {
        let mut cmd = Command::new("ffprobe");
        cmd.args([
            "-v",
            "error",
            "-show_entries",
            "format=start_time,duration:stream=codec_type,avg_frame_rate",
            "-of",
            "default=nw=1",
        ]);
        String::from_utf8_lossy(&run(cmd.arg(path))).into_owned()
    };
    assert_eq!(frames(left), frames(right), "{label}: frame count differs");
    assert_eq!(
        timing(left),
        timing(right),
        "{label}: timing/stream metadata differs"
    );
    // `-f null -` writes the PSNR summary to stderr.
    let psnr_out = Command::new("ffmpeg")
        .args(["-v", "info", "-i"])
        .arg(left)
        .arg("-i")
        .arg(right)
        .args(["-lavfi", "[0:v][1:v]psnr", "-f", "null", "-"])
        .output()
        .expect("run ffmpeg psnr");
    let stderr = String::from_utf8_lossy(&psnr_out.stderr);
    assert!(
        psnr_out.status.success(),
        "{label}: ffmpeg psnr failed: {stderr}"
    );
    let average = stderr
        .lines()
        .rev()
        .find_map(|line| line.split("average:").nth(1))
        .and_then(|rest| rest.split_whitespace().next())
        .unwrap_or_else(|| panic!("no PSNR average in: {stderr}"));
    if average != "inf" {
        let psnr: f64 = average.parse().expect("psnr value");
        assert!(
            psnr >= 45.0,
            "{label}: dropped below parity (average {psnr:.2} dB)"
        );
    }
    let pcm = |path: &Path| -> Vec<u8> {
        let mut probe = Command::new("ffprobe");
        probe.args([
            "-v",
            "error",
            "-select_streams",
            "a",
            "-show_entries",
            "stream=index",
            "-of",
            "csv=p=0",
        ]);
        let has_audio = !String::from_utf8_lossy(&run(probe.arg(path)))
            .trim()
            .is_empty();
        if !has_audio {
            return Vec::new();
        }
        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-v", "error", "-i"]).arg(path).args([
            "-map", "0:a:0", "-ac", "1", "-ar", "16000", "-f", "s16le", "-",
        ]);
        run(&mut cmd)
    };
    let left_pcm = pcm(left);
    let right_pcm = pcm(right);
    assert_eq!(
        left_pcm.is_empty(),
        right_pcm.is_empty(),
        "{label}: audio presence differs"
    );
    assert_eq!(
        left_pcm.len(),
        right_pcm.len(),
        "{label}: audio length differs"
    );
    if !left_pcm.is_empty() {
        let max_diff = pcm_max_diff(&left_pcm, &right_pcm);
        assert!(max_diff <= 4, "{label}: audio samples differ by {max_diff}");
    }
}

#[test]
fn nested_proxy_render_matches_the_flat_equivalent() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut p, red, green, project_path) = media_project(dir.path());
    let tracks = vec![
        video_track(vec![clip(1, red, 0, 2)]),
        video_track(vec![clip(2, green, 0, 1), gap(1)]),
        audio_track(vec![clip(3, red, 0, 2)]),
        Track::with_segments(
            TrackKind::Video,
            vec![Segment::Adjustment(nle_core::timeline::AdjustmentSegment {
                id: 4,
                duration: secs(2),
                effects: vec![nle_core::timeline::Effect::eq(0.0, 1.0, 0.8)],
            })],
        ),
    ];
    let child = make_child(&mut p, "Child", tracks.clone());
    p.timeline.tracks[0].segments = vec![nested(1, child, secs(0), secs(2))];
    let flat = p.with_active_timeline(nle_core::Timeline { tracks });
    let red_source = p.asset(red).expect("red asset").path.clone();
    let green_source = p.asset(green).expect("green asset").path.clone();
    assert_ne!(
        std::fs::read(&red_source).expect("red bytes"),
        std::fs::read(&green_source).expect("green bytes"),
        "fixture assets must be visually distinct so overlay order/omission is caught"
    );

    let nested_path = composite_proxy_with(&p, secs(0), secs(2), &mut |_| {}, &project_path)
        .expect("nested composite proxy");
    let flat_path = composite_proxy_with(&flat, secs(0), secs(2), &mut |_| {}, &project_path)
        .expect("flat composite proxy");
    assert_same_video(
        &nested_path,
        &flat_path,
        "flattened nested proxy matches the flat timeline",
    );
    assert_ne!(
        nested_path, flat_path,
        "the nested path carries its child dependency key"
    );

    // A direct per-segment proxy of the nested reference flattens the child's
    // base/overlay/audio/adjustment tracks too.
    let nested_seg = p.timeline.tracks[0].segments[0].clone();
    let direct_path =
        proxy_for_with(&p, &nested_seg, &mut |_| {}, &project_path).expect("direct nested proxy");
    assert_same_video(
        &direct_path,
        &flat_path,
        "the direct nested segment proxy matches the flat composite",
    );
}

#[test]
fn trimmed_and_recursive_nested_proxy_matches_the_flat_slice() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut p, red, _green, project_path) = media_project(dir.path());

    // Trimmed nested window: source red [1,2) through a child clip [0,2).
    let child = make_child(&mut p, "Child", vec![video_track(vec![clip(1, red, 0, 2)])]);
    let trimmed = nested(4, child, secs(1), secs(2));
    p.timeline.tracks[0].segments = vec![trimmed.clone()];
    let flat = p.with_active_timeline(nle_core::Timeline {
        tracks: vec![video_track(vec![clip(1, red, 1, 2)])],
    });
    let flat_seg = flat.timeline.tracks[0].segments[0].clone();
    let nested_path =
        proxy_for_with(&p, &trimmed, &mut |_| {}, &project_path).expect("nested window proxy");
    let flat_path =
        proxy_for_with(&flat, &flat_seg, &mut |_| {}, &project_path).expect("flat slice proxy");
    assert_same_video(
        &nested_path,
        &flat_path,
        "the trimmed nested window proxy matches its flat slice",
    );

    // Recursive nesting (root -> mid -> leaf) also collapses to the leaf clip.
    let mut r = p.clone();
    let leaf = make_child(&mut r, "Leaf", vec![video_track(vec![clip(1, red, 0, 2)])]);
    let mid = make_child(
        &mut r,
        "Mid",
        vec![video_track(vec![nested(1, leaf, secs(0), secs(2))])],
    );
    let root_nested = nested(1, mid, secs(1), secs(2));
    r.timeline.tracks[0].segments = vec![root_nested.clone()];
    let recursive_path = proxy_for_with(&r, &root_nested, &mut |_| {}, &project_path)
        .expect("recursive nested proxy");
    assert_same_video(
        &recursive_path,
        &flat_path,
        "recursive nesting renders the same trimmed leaf frames",
    );
}

#[test]
fn nested_cache_keys_follow_child_edits_windows_and_recursion() {
    let mut p = video_project();
    let child = make_child(&mut p, "Child", vec![video_track(vec![clip(1, 1, 0, 2)])]);
    let seg = nested(4, child, secs(0), secs(2));
    p.timeline.tracks[0].segments = vec![seg.clone()];
    let cleared = without_post(&p);
    let base_proxy = proxy_hash(&cleared, &seg, 320, 240);
    let base_tracks = slice_tracks(&p, secs(0), secs(2)).expect("flat slice");
    let base_span = span_hash(&cleared, &base_tracks, 320, 240);
    let base_still = still_hash(&p, secs(0), secs(1), 320, 240).expect("still key");

    // Edit the referenced child content while the parent nested segment and
    // the passed segment stay identical: the dependency digest must move.
    if let Segment::Clip(c) = &mut p.sequence_mut(child).unwrap().timeline.tracks[0].segments[0] {
        c.asset_in = secs(1);
        c.asset_out = secs(3);
    }
    let cleared = without_post(&p);
    assert_ne!(
        proxy_hash(&cleared, &seg, 320, 240),
        base_proxy,
        "editing the nested child invalidates a per-segment proxy key"
    );
    assert_ne!(
        span_hash(&cleared, &base_tracks, 320, 240),
        base_span,
        "editing the nested child invalidates a span proxy key even for the same slice"
    );
    assert_ne!(
        still_hash(&p, secs(0), secs(1), 320, 240).unwrap(),
        base_still,
        "editing the nested child invalidates the still cache key"
    );

    // Restore the child and change only the nested trim window.
    if let Segment::Clip(c) = &mut p.sequence_mut(child).unwrap().timeline.tracks[0].segments[0] {
        c.asset_in = secs(0);
        c.asset_out = secs(2);
    }
    let trimmed = nested(4, child, secs(0), secs(1));
    p.timeline.tracks[0].segments = vec![trimmed.clone()];
    assert_ne!(
        proxy_hash(&without_post(&p), &trimmed, 320, 240),
        base_proxy,
        "changing the nested trim window changes the key"
    );
    assert_ne!(
        span_hash(&without_post(&p), &base_tracks, 320, 240),
        base_span,
        "the dependency digest includes the nested trim window"
    );

    // Recursive grandchild edits propagate to the parent key.
    let mut r = video_project();
    let leaf = make_child(&mut r, "Leaf", vec![video_track(vec![clip(1, 1, 0, 2)])]);
    let mid = make_child(
        &mut r,
        "Mid",
        vec![video_track(vec![nested(1, leaf, secs(0), secs(2))])],
    );
    let root = nested(9, mid, secs(0), secs(2));
    r.timeline.tracks[0].segments = vec![root.clone()];
    let before = proxy_hash(&without_post(&r), &root, 320, 240);
    if let Segment::Clip(c) = &mut r.sequence_mut(leaf).unwrap().timeline.tracks[0].segments[0] {
        c.asset_in = secs(1);
        c.asset_out = secs(3);
    }
    assert_ne!(
        proxy_hash(&without_post(&r), &root, 320, 240),
        before,
        "editing a grandchild invalidates the recursive parent key"
    );

    // An unreferenced sequence does not perturb a flat project's key.
    let flat = video_project();
    let flat_seg = clip(1, 1, 0, 2);
    let mut with_child = flat.clone();
    let _unused = make_child(
        &mut with_child,
        "Unused",
        vec![video_track(vec![clip(1, 1, 0, 2)])],
    );
    assert_eq!(
        proxy_hash(&without_post(&flat), &flat_seg, 320, 240),
        proxy_hash(&without_post(&with_child), &flat_seg, 320, 240),
        "flat keys stay identical when no nested reference exists"
    );
}

#[test]
fn nested_proxy_flatten_refusals_are_typed_and_write_no_cache() {
    // Child settings mismatch.
    let mut p = video_project();
    let video = p.video.clone();
    let mismatch = p
        .add_sequence("Mismatch", Some(secs(24)), video)
        .expect("child");
    p.sequence_mut(mismatch).unwrap().timeline.tracks = vec![video_track(vec![clip(1, 1, 0, 1)])];
    let nested_seg = nested(1, mismatch, secs(0), secs(1));
    p.timeline.tracks[0].segments = vec![nested_seg.clone()];
    let dir = tempfile::tempdir().unwrap();
    let project_path = dir.path().join("nile.json");
    let err = proxy_for_with(&p, &nested_seg, &mut |_| {}, &project_path)
        .expect_err("nested settings mismatch must refuse");
    assert!(
        matches!(
            err,
            ProxyError::Flatten(FlattenError::SettingsMismatch {
                sequence,
                field: "fps",
            }) if sequence == mismatch
        ),
        "{err:?}"
    );
    assert!(
        proxy_cache_dir(&project_path).read_dir().is_err(),
        "a refused nested proxy writes no cache entry"
    );
    assert!(matches!(
        composite_proxy_with(&p, secs(0), secs(1), &mut |_| {}, &project_path),
        Err(ProxyError::Flatten(FlattenError::SettingsMismatch {
            field: "fps",
            ..
        }))
    ));

    // A nested window cutting a child transition is refused typed.
    let mut cut = video_project();
    let cut_child = make_child(
        &mut cut,
        "Cut",
        vec![video_track(vec![
            clip(1, 1, 0, 2),
            Segment::Transition(Transition {
                id: 2,
                dur: secs(1),
                kind: TransitionKind::Dissolve,
                a: TransitionSource::Clip {
                    asset: 1,
                    src_in: secs(2),
                    src_out: secs(3),
                    effects: Vec::new(),
                    owner: None,
                },
                b: TransitionSource::Clip {
                    asset: 1,
                    src_in: secs(1),
                    src_out: secs(2),
                    effects: Vec::new(),
                    owner: None,
                },
            }),
            clip(3, 1, 2, 4),
        ])],
    );
    let cut_seg = nested(1, cut_child, secs(1), Seconds::new(5, 2));
    cut.timeline.tracks[0].segments = vec![cut_seg.clone()];
    assert!(matches!(
        proxy_for_with(&cut, &cut_seg, &mut |_| {}, &project_path),
        Err(ProxyError::Flatten(FlattenError::TransitionCut {
            sequence,
            ..
        })) if sequence == cut_child
    ));

    // A cyclic nested reference is a typed refusal from slicing too.
    let mut cyc = video_project();
    let video = cyc.video.clone();
    let second = cyc.add_sequence("Second", cyc.fps, video).unwrap();
    cyc.sequence_mut(second).unwrap().timeline.tracks =
        vec![video_track(vec![nested(1, second, secs(0), secs(1))])];
    cyc.timeline.tracks[0].segments = vec![nested(1, second, secs(0), secs(1))];
    assert!(matches!(
        slice_tracks(&cyc, secs(0), secs(1)),
        Err(ProxyError::Flatten(FlattenError::SelfReference { .. }))
    ));
}

#[test]
fn nested_direct_proxy_key_hashes_child_leaf_assets_and_filters() {
    use nle_core::timeline::{TextSegment, TextStyle};
    use std::time::{Duration, SystemTime};

    let dir = tempfile::tempdir().expect("tempdir");
    let a = dir.path().join("child-a.mp4");
    let b = dir.path().join("child-b.mp4");
    let lut = dir.path().join("grade.cube");
    let font = dir.path().join("font.ttf");
    for (path, bytes) in [
        (&a, b"a".as_slice()),
        (&b, b"b".as_slice()),
        (&lut, b"LUT_3D_SIZE 2\n"),
        (&font, b"font"),
    ] {
        std::fs::write(path, bytes).expect("fixture file");
    }
    let mut p = video_project();
    p.media[0].path = a.clone();
    let mut clip = Clip::new(1, 1, secs(0), secs(2));
    clip.effects = vec![Effect::lut(lut.to_string_lossy().into_owned())];
    let child = make_child(
        &mut p,
        "Child",
        vec![
            video_track(vec![Segment::Clip(clip)]),
            video_track(vec![Segment::Text(TextSegment {
                id: 2,
                duration: secs(2),
                text: "Nested".into(),
                style: TextStyle {
                    font: Some(font.to_string_lossy().into_owned()),
                    ..Default::default()
                },
            })]),
        ],
    );
    // The bare nested segment is not on the active root timeline: direct
    // proxy hashing must still inspect the child's flattened leaf inputs.
    let seg = nested(4, child, secs(0), secs(2));
    p.timeline.tracks[0].segments = vec![gap(1)];
    let base = proxy_hash(&without_post(&p), &seg, 320, 240);

    let mut moved = p.clone();
    moved.media[0].path = b.clone();
    assert_ne!(
        proxy_hash(&without_post(&moved), &seg, 320, 240),
        base,
        "child leaf asset path is part of the direct nested key"
    );

    let touch = |path: &Path| {
        std::fs::File::options()
            .write(true)
            .open(path)
            .expect("open fixture")
            .set_modified(SystemTime::now() + Duration::from_secs(5))
            .expect("touch fixture");
    };
    let mut before = base;
    touch(&a);
    let after_asset = proxy_hash(&without_post(&p), &seg, 320, 240);
    assert_ne!(
        after_asset, before,
        "child leaf asset mtime is part of the direct nested key"
    );
    before = after_asset;
    touch(&lut);
    let after_lut = proxy_hash(&without_post(&p), &seg, 320, 240);
    assert_ne!(
        after_lut, before,
        "child LUT file mtime is part of the direct nested key"
    );
    before = after_lut;
    touch(&font);
    let after_font = proxy_hash(&without_post(&p), &seg, 320, 240);
    assert_ne!(
        after_font, before,
        "child text font mtime is part of the direct nested key"
    );
    before = after_font;
    p.media[0].probe.streams.clear();
    assert_ne!(
        proxy_hash(&without_post(&p), &seg, 320, 240),
        before,
        "child leaf asset probe is part of the direct nested key"
    );
}

#[test]
fn assert_same_video_compares_s16_samples() {
    let sample = |v: i16| v.to_le_bytes();
    let max_diff = |left: &[i16], right: &[i16]| {
        let left: Vec<u8> = left.iter().flat_map(|v| sample(*v)).collect();
        let right: Vec<u8> = right.iter().flat_map(|v| sample(*v)).collect();
        pcm_max_diff(&left, &right)
    };
    assert_eq!(
        max_diff(&[-1, 0], &[0, 0]),
        1,
        "sign crossing is one sample"
    );
    assert_eq!(max_diff(&[255, 0], &[1019, 0]), 764, "byte carry is not 4");
    assert_eq!(max_diff(&[0], &[0]), 0);
}
