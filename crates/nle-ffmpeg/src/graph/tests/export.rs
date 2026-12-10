//! Export plumbing: encoder tails and the ffmpeg-version error.

use super::*;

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
