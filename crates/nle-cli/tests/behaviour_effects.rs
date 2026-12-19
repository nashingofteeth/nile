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

fn grey_swatch(s: &Sandbox) {
    let out = Command::new("ffmpeg")
        .current_dir(s.path())
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=320x240:d=1:r=30",
            "-vf",
            "drawbox=x=0:y=0:w=100:h=240:color=0x303030:t=fill,\
             drawbox=x=110:y=0:w=100:h=240:color=0x808080:t=fill,\
             drawbox=x=220:y=0:w=100:h=240:color=0xd0d0d0:t=fill",
            "-c:v",
            "libx264",
            "-preset",
            "fast",
            "-crf",
            "18",
            "-pix_fmt",
            "yuv420p",
            "swatch.mp4",
        ])
        .output()
        .expect("spawn ffmpeg swatch");
    assert!(
        out.status.success(),
        "swatch encode: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn eq_colour_controls_grade_temperature_tint_and_tones() {
    let s = Sandbox::new();
    grey_swatch(&s);
    s.ok(&["init"]);
    s.ok(&["import", "swatch.mp4"]);
    s.ok(&["add", "swatch.mp4", "--in", "0", "--out", "1"]);
    s.ok(&["effect", "eq", "--clip", "1"]);
    s.export("eq-neutral.mp4");
    let sample = |file: &str| {
        [
            s.px_at(file, 0.5, 50, 120),
            s.px_at(file, 0.5, 160, 120),
            s.px_at(file, 0.5, 270, 120),
        ]
    };
    let neutral = sample("eq-neutral.mp4");
    assert!(neutral[0][0] < neutral[1][0] && neutral[1][0] < neutral[2][0]);

    // Temperature: low K is warm (more red, less blue), high K is cool.
    s.ok(&["effect", "eq", "--clip", "1", "--temperature", "4000"]);
    s.export("eq-warm.mp4");
    let warm = sample("eq-warm.mp4");
    assert!(warm[1][0] > warm[1][2], "warm mid: {:?}", warm[1]);
    assert!(warm[1][2] < neutral[1][2], "warm lowers blue");
    s.ok(&["effect", "eq", "--clip", "1", "--temperature", "9000"]);
    s.export("eq-cool.mp4");
    let cool = sample("eq-cool.mp4");
    assert!(cool[1][2] > cool[1][0], "cool mid: {:?}", cool[1]);
    assert!(cool[1][0] < neutral[1][0], "cool lowers red");

    // Tint: positive is magenta (red/blue over green), negative is green.
    s.ok(&["effect", "eq", "--clip", "1", "--tint", "0.6"]);
    s.export("eq-magenta.mp4");
    let magenta = sample("eq-magenta.mp4");
    assert!(
        magenta[1][0] > magenta[1][1] && magenta[1][2] > magenta[1][1],
        "magenta tint: {:?}",
        magenta[1]
    );
    s.ok(&["effect", "eq", "--clip", "1", "--tint", "-0.6"]);
    s.export("eq-green.mp4");
    let green = sample("eq-green.mp4");
    assert!(
        green[1][1] > green[1][0] && green[1][1] > green[1][2],
        "green tint: {:?}",
        green[1]
    );

    // Shadows lift/crush the dark swatch; highlights boost/recover the bright.
    s.ok(&["effect", "eq", "--clip", "1", "--shadows", "0.6"]);
    s.export("eq-shadows-lift.mp4");
    let lift = sample("eq-shadows-lift.mp4");
    assert!(lift[0][0] > neutral[0][0], "shadow lift: {:?}", lift[0]);
    s.ok(&["effect", "eq", "--clip", "1", "--shadows", "-0.6"]);
    s.export("eq-shadows-crush.mp4");
    let crush = sample("eq-shadows-crush.mp4");
    assert!(crush[0][0] < neutral[0][0], "shadow crush: {:?}", crush[0]);

    s.ok(&["effect", "eq", "--clip", "1", "--highlights", "0.6"]);
    s.export("eq-highlights-boost.mp4");
    let boost = sample("eq-highlights-boost.mp4");
    assert!(
        boost[2][0] > neutral[2][0],
        "highlight boost: {:?} vs {:?}",
        boost[2],
        neutral[2]
    );
    s.ok(&["effect", "eq", "--clip", "1", "--highlights", "-0.6"]);
    s.export("eq-highlights-recover.mp4");
    let recover = sample("eq-highlights-recover.mp4");
    assert!(
        recover[2][0] < neutral[2][0],
        "highlight recovery: {:?} vs {:?}",
        recover[2],
        neutral[2]
    );
}

#[test]
fn eq_colour_controls_clip_at_bounds() {
    let s = Sandbox::new();
    grey_swatch(&s);
    s.ok(&["init"]);
    s.ok(&["import", "swatch.mp4"]);
    s.ok(&["add", "swatch.mp4", "--in", "0", "--out", "1"]);
    s.ok(&["effect", "eq", "--clip", "1"]);
    s.export("eq-bounds-neutral.mp4");
    let sample = |file: &str| {
        [
            s.px_at(file, 0.5, 50, 120),
            s.px_at(file, 0.5, 160, 120),
            s.px_at(file, 0.5, 270, 120),
        ]
    };
    let neutral = sample("eq-bounds-neutral.mp4");

    // Inclusive endpoints are accepted and reach the clipping boundaries.
    s.ok(&["effect", "eq", "--clip", "1", "--temperature", "1000"]);
    s.export("eq-temp-min.mp4");
    let temp_min = sample("eq-temp-min.mp4");
    assert_eq!(temp_min[1][2], 0, "warm 1000 K clips the blue channel");
    s.ok(&["effect", "eq", "--clip", "1", "--temperature", "40000"]);
    s.export("eq-temp-max.mp4");
    let temp_max = sample("eq-temp-max.mp4");
    assert!(
        temp_max[1][2] > temp_max[1][0],
        "cool 40000 K: {:?}",
        temp_max[1]
    );

    s.ok(&["effect", "eq", "--clip", "1", "--tint", "1"]);
    s.export("eq-tint-max.mp4");
    let tint_max = sample("eq-tint-max.mp4");
    assert!(
        tint_max[2][0] >= 250 && tint_max[2][2] >= 250,
        "magenta clips red/blue near high: {:?}",
        tint_max[2]
    );
    assert!(tint_max[2][1] < tint_max[2][0]);
    s.ok(&["effect", "eq", "--clip", "1", "--tint", "-1"]);
    s.export("eq-tint-min.mp4");
    let tint_min = sample("eq-tint-min.mp4");
    assert_eq!(
        (tint_min[0][0], tint_min[0][2]),
        (0, 0),
        "green clips red/blue low: {:?}",
        tint_min[0]
    );
    assert!(tint_min[0][1] > tint_min[0][0]);

    s.ok(&["effect", "eq", "--clip", "1", "--shadows", "1"]);
    s.export("eq-shadows-max.mp4");
    let shadows_max = sample("eq-shadows-max.mp4");
    assert!(shadows_max[0][0] > neutral[0][0]);
    s.ok(&["effect", "eq", "--clip", "1", "--shadows", "-1"]);
    s.export("eq-shadows-min.mp4");
    let shadows_min = sample("eq-shadows-min.mp4");
    assert_eq!(shadows_min[0], [0, 0, 0], "crush clips shadows to black");

    s.ok(&["effect", "eq", "--clip", "1", "--highlights", "1"]);
    s.export("eq-highlights-max.mp4");
    let highlights_max = sample("eq-highlights-max.mp4");
    assert!(
        highlights_max[2].iter().all(|v| *v >= 250),
        "boost clips highlights near white: {:?}",
        highlights_max[2]
    );
    s.ok(&["effect", "eq", "--clip", "1", "--highlights", "-1"]);
    s.export("eq-highlights-min.mp4");
    let highlights_min = sample("eq-highlights-min.mp4");
    assert!(
        highlights_min[1].iter().all(|v| *v <= 5),
        "recovery clips mid burn near black: {:?}",
        highlights_min[1]
    );
    assert!(highlights_min[2][0] < neutral[2][0]);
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
