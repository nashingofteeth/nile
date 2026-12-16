//! Behaviour: the general keyed-effect stack renders through one compiler and
//! a keyed crop + keyed eq/scale keeps frame count, size, contiguous PTS and
//! canvas-space pixels.

mod common;

use std::process::Command;

use common::*;

fn max_pts_gap(s: &Sandbox, file: &str) -> f64 {
    let out = Command::new("ffprobe")
        .current_dir(s.path())
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "packet=pts_time",
            "-of",
            "csv=p=0",
            file,
        ])
        .output()
        .expect("spawn ffprobe");
    assert!(
        out.status.success(),
        "ffprobe pts {file}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut pts: Vec<f64> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| line.trim().trim_end_matches(',').parse().ok())
        .collect();
    pts.sort_by(|a, b| a.total_cmp(b));
    pts.windows(2)
        .map(|pair| pair[1] - pair[0])
        .fold(0.0, f64::max)
}

fn video_size(s: &Sandbox, file: &str) -> (u32, u32) {
    let out = Command::new("ffprobe")
        .current_dir(s.path())
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
            "-of",
            "csv=p=0",
            file,
        ])
        .output()
        .expect("spawn ffprobe");
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    let mut parts = text.trim().split(',');
    (
        parts.next().and_then(|v| v.parse().ok()).expect("width"),
        parts.next().and_then(|v| v.parse().ok()).expect("height"),
    )
}

#[test]
fn a_keyed_crop_and_keyed_eq_and_scale_render_one_stack() {
    let s = Sandbox::new();
    s.base(); // red 0..2, green 2..4, blue 4..6 at 320×240, 30 fps

    // Keyed crop beside keyed eq and scale on clip #1: every kind takes a
    // static base then a keyframe at 2 s (the clip end).
    s.ok(&[
        "effect", "crop", "--clip", "1", "--x", "0", "--y", "0", "--w", "100", "--h", "100",
    ]);
    s.ok(&[
        "effect", "crop", "--clip", "1", "--at", "1.5", "--x", "10", "--y", "10", "--w", "50",
        "--h", "50", "--ease", "linear",
    ]);
    s.ok(&[
        "effect",
        "eq",
        "--clip",
        "1",
        "--brightness",
        "0",
        "--contrast",
        "1",
        "--saturation",
        "1",
    ]);
    s.ok(&[
        "effect",
        "eq",
        "--clip",
        "1",
        "--at",
        "1.5",
        "--brightness",
        "-0.5",
        "--contrast",
        "1",
        "--saturation",
        "1",
        "--ease",
        "linear",
    ]);
    s.ok(&["effect", "scale", "--clip", "1", "--w", "100", "--h", "100"]);
    s.ok(&[
        "effect", "scale", "--clip", "1", "--at", "1.5", "--w", "50", "--h", "50", "--ease",
        "linear",
    ]);

    let report = s.export_report("effects.mp4");
    assert!(
        report.contains("180 frames"),
        "the timeline keeps its full frame count: {report}"
    );
    assert_eq!(s.frame_count("effects.mp4"), 180, "6 s @ 30 fps");
    assert_eq!(video_size(&s, "effects.mp4"), (320, 240), "output size");
    let gap = max_pts_gap(&s, "effects.mp4");
    assert!(
        gap <= 1.0 / 30.0 + 1e-4,
        "PTS stays contiguous across keyed passes: max gap {gap}"
    );

    // Early in the ramp the crop is nearly full-frame and the eq/scale barely
    // moved: a point well inside the clip stays red. By the clip end the crop
    // window is canvas-space (corner black) and the eq darkened the scaled
    // red box, which is still present inside the canvas.
    let early = s.px_at("effects.mp4", 0.1, 32, 24);
    assert!(
        early[0] > 180 && early[1] < 70 && early[2] < 70,
        "early red frame: {early:?}"
    );
    let corner = s.px_at("effects.mp4", 1.9, 4, 4);
    assert!(
        corner[0] < 30 && corner[1] < 30 && corner[2] < 30,
        "the keyed crop leaves canvas-space black at the corner: {corner:?}"
    );
    let centre = s.px_at("effects.mp4", 1.9, 112, 84);
    assert!(
        centre[0] > 40 && centre[1] < 50 && centre[2] < 50,
        "the scaled/darkened red box is still drawn inside the canvas: {centre:?}"
    );
    assert!(
        centre[0] < early[0],
        "the keyed eq darkened the box: {centre:?} vs {early:?}"
    );
}
