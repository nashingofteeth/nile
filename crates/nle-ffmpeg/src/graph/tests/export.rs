//! Export plumbing: encoder tails and the ffmpeg-version error.

use super::*;
use std::path::Path;

#[test]
fn an_old_ffmpeg_failure_names_the_requirement() {
    let status = std::process::Command::new("false").status().unwrap();
    let e = FfmpegError::Failed {
        status,
        tail: "Unrecognized option '/filter_complex'.".into(),
    };
    let msg = explain_old_ffmpeg(e).to_string();
    assert!(msg.contains("ffmpeg 9"), "{msg}");
}

#[test]
fn hw_encoders_route_vout_through_hwupload() {
    let (g, vmap) = apply_encoder_tail("[vout]\n".into(), Encoder::Vaapi, "vout");
    assert_eq!(vmap, "venc");
    assert!(g.contains("[vout]format=nv12,hwupload[venc]"), "{g}");

    let (g, _) = apply_encoder_tail("[vout]\n".into(), Encoder::Qsv, "vout");
    assert!(
        g.contains("[vout]format=nv12,hwupload=extra_hw_frames=64[venc]"),
        "{g}"
    );

    // VideoToolbox uploads internally: pin the pixel format, no hwupload.
    let (g, vmap) = apply_encoder_tail("[vout]\n".into(), Encoder::VideoToolbox, "vout");
    assert_eq!(vmap, "venc");
    assert!(g.contains("[vout]format=yuv420p[venc]"), "{g}");
    assert!(!g.contains("hwupload"), "{g}");

    let (g, vmap) = apply_encoder_tail("[vout]\n".into(), Encoder::Cpu, "vout");
    assert_eq!(vmap, "vout");
    assert_eq!(g, "[vout]\n");
}

/// A still is one composite frame through the preview graph, written as PNG.
#[test]
fn a_still_renders_one_frame_to_png() {
    let dir = tempfile::tempdir().unwrap();
    let media = dir.path().join("frame.mp4");
    let status = std::process::Command::new("ffmpeg")
        .args([
            "-y",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=320x240:d=1:r=30",
            "-an",
            media.to_str().unwrap(),
        ])
        .status()
        .expect("ffmpeg");
    assert!(status.success(), "generate fixture");

    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    let probe = crate::probe(&media).unwrap();
    let (asset, _) = p.add_asset(media, probe).unwrap();
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
        1,
        asset,
        Seconds::from_integer(0),
        Seconds::from_integer(1),
    ))];

    let out = dir.path().join("still.png");
    still_quiet(&p, Seconds::from_integer(0), &out).unwrap();
    let bytes = std::fs::read(&out).unwrap();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "a PNG frame");
}

/// The still decide/apply split names one frame and seeks each input to its
/// in-point; no ffmpeg process is needed to inspect the graph and argv.
#[test]
fn a_still_plan_trims_one_frame_at_the_requested_position() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    let (asset, _) = p
        .add_asset(
            "/media/red.mp4".into(),
            probe_report("5", 320, 240, "30/1", false),
        )
        .unwrap();
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
        1,
        asset,
        Seconds::from_integer(1),
        Seconds::from_integer(3),
    ))];

    let at = Seconds::new(5, 2);
    let command = still_command(&p, at, false).expect("still graph");
    let start = nle_core::secs_f64(&at);
    let frame = nle_core::secs_f64(&Seconds::new(1, 30));
    let trim = format!("[vout]trim=start={start}:duration={frame}");
    assert!(
        command.graph.contains(&trim),
        "one-frame trim:\n{}",
        command.graph
    );

    let script = Path::new("/tmp/still-graph.txt");
    let output = Path::new("frame.png");
    let args = still_args(&command, script, output);
    assert!(
        args.windows(2).any(|w| w == ["-ss", "1"]),
        "input seek: {args:?}"
    );
    assert!(
        args.windows(2).any(|w| w == ["-map", "[vout_range]"]),
        "map the ranged video: {args:?}"
    );
    assert!(
        args.windows(2).any(|w| w == ["-frames:v", "1"]),
        "one output frame: {args:?}"
    );
    assert!(
        args.windows(2).any(|w| w == ["-update", "1"]),
        "overwrite image: {args:?}"
    );
    assert_eq!(args.last().map(String::as_str), Some("frame.png"));
    assert_eq!(
        args[args.len() - 2],
        "--",
        "the still output stays behind the option terminator: {args:?}"
    );
    let dash = still_args(&command, script, Path::new("-frame.png"));
    assert_eq!(
        &dash[dash.len() - 2..],
        ["--", "-frame.png"],
        "a dash-prefixed still output is positional: {dash:?}"
    );
}

/// A preview seeks each input to the clip's `asset_in`, not the timeline
/// offset: a clip after a 5 s gap from source 1 s must still show source 1
/// (red), not source 5 (green) or nothing.
#[test]
fn a_preview_window_seeks_to_the_clips_in_point() {
    let dir = tempfile::tempdir().unwrap();
    let media = dir.path().join("two-colour.mp4");
    let status = std::process::Command::new("ffmpeg")
        .args([
            "-y",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=320x240:d=3:r=30",
            "-f",
            "lavfi",
            "-i",
            "color=c=green:s=320x240:d=3:r=30",
            "-filter_complex",
            "[0:v][1:v]concat=n=2:v=1:a=0,format=yuv420p",
            "-t",
            "6",
        ])
        .arg(&media)
        .status()
        .expect("ffmpeg");
    assert!(status.success(), "generate fixture");

    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    let probe = crate::probe(&media).unwrap();
    let (asset, _) = p.add_asset(media, probe).unwrap();
    // A 5 s gap, then a 1 s clip from source 1 s (the red half).
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Gap(nle_core::timeline::Gap {
            duration: Seconds::from_integer(5),
        }),
        Segment::Clip(Clip::new(
            1,
            asset,
            Seconds::from_integer(1),
            Seconds::from_integer(2),
        )),
    ];

    let out = dir.path().join("preview.mp4");
    let spec = ExportSpec {
        output: out.clone(),
        encoder: Encoder::Cpu,
        crf: 18,
        preset: "ultrafast".into(),
        bitrate: "8M".into(),
        audio: AudioCodec::Aac,
        gain_db: None,
        preview: true,
        seek: true,
    };
    export_quiet(&p, &spec).unwrap();

    let pixel = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-ss", "5.5", "-i"])
        .arg(&out)
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .expect("ffmpeg");
    let rgb = &pixel.stdout;
    assert!(
        rgb.len() >= 3 && rgb[0] > rgb[1].saturating_add(40),
        "the clip shows source 1 s (red), not the gap or source 5 s: {rgb:?}"
    );
}

fn rendered_frames(path: &std::path::Path) -> i64 {
    let out = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-count_frames",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=nb_read_frames",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .expect("ffprobe");
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .expect("a frame count")
}

/// The end-card split from the craft-wrapped report: one still, three adjacent
/// source spans summing to 94/15 s (188 frames at 30 fps). The image input must
/// loop at the sequence rate, or each split adds a frame (190 before the fix).
#[test]
fn a_split_still_exports_the_plan_frame_count() {
    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("still.png");
    let status = std::process::Command::new("ffmpeg")
        .args([
            "-y",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=320x240:d=1",
            "-frames:v",
            "1",
        ])
        .arg(&png)
        .status()
        .expect("ffmpeg");
    assert!(status.success(), "generate a PNG still");

    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    let probe = crate::probe(&png).unwrap();
    let (asset, _) = p.add_asset(png, probe).unwrap();
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip::new(1, asset, Seconds::new(1, 5), Seconds::new(14, 3))),
        Segment::Clip(Clip::new(
            2,
            asset,
            Seconds::new(14, 3),
            Seconds::new(37, 6),
        )),
        Segment::Clip(Clip::new(
            3,
            asset,
            Seconds::new(37, 6),
            Seconds::new(97, 15),
        )),
    ];

    let out = dir.path().join("split.mp4");
    let spec = ExportSpec {
        output: out.clone(),
        encoder: Encoder::Cpu,
        crf: 18,
        preset: "ultrafast".into(),
        bitrate: "8M".into(),
        audio: AudioCodec::Aac,
        gain_db: None,
        preview: false,
        seek: false,
    };
    export_quiet(&p, &spec).unwrap();
    assert_eq!(
        rendered_frames(&out),
        188,
        "the split still exports exactly the model's frames"
    );
}

#[cfg(unix)]
#[test]
fn non_utf8_inputs_refuse_before_running() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;
    use std::path::PathBuf;
    let dir = tempfile::tempdir().unwrap();
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    let raw = PathBuf::from(OsStr::from_bytes(b"in-\xff.mp4"));
    let (asset, _) = p
        .add_asset(raw, probe_report("5", 320, 240, "30/1", false))
        .unwrap();
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
        1,
        asset,
        Seconds::from_integer(0),
        Seconds::from_integer(1),
    ))];
    p.audio.normalize = true;
    let out = dir.path().join("out.mp4");
    let preview = ExportSpec {
        output: out.clone(),
        encoder: Encoder::Cpu,
        crf: 18,
        preset: "ultrafast".into(),
        bitrate: "8M".into(),
        audio: AudioCodec::Aac,
        gain_db: None,
        preview: true,
        seek: true,
    };
    let deliverable = ExportSpec {
        preview: false,
        seek: false,
        ..preview.clone()
    };
    for result in [
        export_quiet(&p, &preview),
        export_quiet(&p, &deliverable),
        export_audio_quiet(&p, &out),
        still_quiet(&p, Seconds::from_integer(0), &out),
        still_export_quiet(&p, Seconds::from_integer(0), &out),
    ] {
        assert!(matches!(result, Err(ExportError::NonUtf8Input(_))));
    }
}
