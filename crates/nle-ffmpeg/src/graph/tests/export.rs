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
