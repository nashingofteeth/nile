//! Behaviour: the sequence fit modes on a real export.
//!

mod common;

use std::process::Command;

use common::*;

/// A blue 4:3 source with a red band on its left edge, so stretch, contain
/// and cover leave different pixels at the corner.
fn band_source(s: &Sandbox) {
    let out = Command::new("ffmpeg")
        .current_dir(s.path())
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:s=320x240:r=30:d=2",
            "-vf",
            "drawbox=x=0:y=0:w=40:h=240:color=red:t=fill",
            "-c:v",
            "libx264",
            "-preset",
            "fast",
            "-crf",
            "18",
            "-pix_fmt",
            "yuv420p",
            "band.mp4",
        ])
        .output()
        .expect("spawn ffmpeg");
    assert!(
        out.status.success(),
        "band source: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn fit_contain_letterboxes_and_cover_crops_the_band() {
    let s = Sandbox::new();
    band_source(&s);
    s.ok(&["init", "--force"]);
    s.ok(&["import", "band.mp4"]);
    s.ok(&["add", "band.mp4", "--in", "0", "--out", "1"]);

    s.ok(&[
        "sequence", "derive", "--from", "1", "--name", "Contain", "--size", "180x320", "--fit",
        "contain",
    ]);
    s.ok(&["sequence", "use", "2"]);
    s.export("contain.mp4");
    let bar = pixel_at(&s, "contain.mp4", 0, 0, 0);
    let centre = pixel_at(&s, "contain.mp4", 0, 90, 160);
    assert!(bar.iter().all(|&c| c < 12), "top bar is black: {bar:?}");
    assert!(
        centre[2] > 200 && centre[0] < 60,
        "centre is blue: {centre:?}"
    );

    // Cover removes the left band; stretch would keep it at the corner.
    s.ok(&[
        "sequence", "derive", "--from", "1", "--name", "Cover", "--size", "180x320", "--fit",
        "cover",
    ]);
    s.ok(&["sequence", "use", "3"]);
    s.export("cover.mp4");
    let corner = pixel_at(&s, "cover.mp4", 0, 0, 0);
    let centre = pixel_at(&s, "cover.mp4", 0, 90, 160);
    assert!(
        corner[2] > 200 && corner[0] < 60,
        "cover cropped the red band away: {corner:?}"
    );
    assert!(
        centre[2] > 200 && centre[0] < 60,
        "centre is blue: {centre:?}"
    );
}

/// A vertical 9:16 source with a red top band, blue middle and green bottom,
/// so a height crop that keeps the top is visibly not a full-height window.
fn vertical_source(s: &Sandbox) {
    let out = Command::new("ffmpeg")
        .current_dir(s.path())
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=green:s=180x320:r=30:d=2",
            "-vf",
            "drawbox=x=0:y=0:w=180:h=128:color=red:t=fill,\
             drawbox=x=0:y=128:w=180:h=64:color=blue:t=fill",
            "-c:v",
            "libx264",
            "-preset",
            "fast",
            "-crf",
            "18",
            "-pix_fmt",
            "yuv420p",
            "vertical.mp4",
        ])
        .output()
        .expect("spawn ffmpeg");
    assert!(
        out.status.success(),
        "vertical source: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn a_vertical_source_reframes_to_the_sequence_aspect() {
    let s = Sandbox::new();
    vertical_source(&s);
    s.ok(&["init", "--force"]);
    s.ok(&["import", "vertical.mp4"]);
    s.ok(&[
        "sequence", "add", "Wide", "--width", "320", "--height", "180",
    ]);
    s.ok(&["sequence", "use", "2"]);
    s.ok(&["add", "vertical.mp4", "--in", "0", "--out", "1"]);
    // The keyed window is a canvas-space 33% height band (the nearest
    // authoring rung to 9:16 in 16:9); the sequence fit maps the canvas at
    // the end, so the top band sits over black rather than filling the frame.
    s.ok(&[
        "effect", "crop", "--clip", "1", "--x", "0", "--y", "0", "--w", "100", "--h", "100",
    ]);
    s.ok(&[
        "effect", "crop", "--clip", "1", "--at", "0", "--x", "0", "--y", "0", "--w", "100", "--h",
        "33",
    ]);
    s.export("reframed.mp4");
    assert_eq!(s.size("reframed.mp4"), (320, 180), "the sequence aspect");
    // The top band is kept on the canvas (red across the top); the cropped
    // lower canvas is black, not green.
    for (x, y) in [(0, 0), (160, 0), (319, 10)] {
        let got = pixel_at(&s, "reframed.mp4", 0, x, y);
        assert!(
            got[0] > 200 && got[1] < 40 && got[2] < 40,
            "({x},{y}) is the kept top band: {got:?}"
        );
    }
    for (x, y) in [(0, 179), (319, 179)] {
        let got = pixel_at(&s, "reframed.mp4", 0, x, y);
        assert!(
            got.iter().all(|&c| c < 40),
            "({x},{y}) is masked canvas below the band: {got:?}"
        );
    }

    // Keyed crop now stacks with other effects (no keyed-crop exclusivity).
    s.ok(&["effect", "scale", "--clip", "1", "--w", "100", "--h", "100"]);
}

/// A keyed crop is a canvas-space window; the sequence fit maps the whole
/// canvas. A 4:3 source in a portrait `contain` canvas gets letterbox bars
/// and the masked half of the canvas stays black beside the kept window.
#[test]
fn a_keyed_crop_honours_the_sequence_fit() {
    let s = Sandbox::new();
    band_source(&s);
    s.ok(&["init", "--force"]);
    s.ok(&["import", "band.mp4"]);
    s.ok(&["add", "band.mp4", "--in", "0", "--out", "1"]);
    s.ok(&[
        "sequence", "derive", "--from", "1", "--name", "Portrait", "--size", "180x320", "--fit",
        "contain",
    ]);
    s.ok(&["sequence", "use", "2"]);
    s.ok(&[
        "effect", "crop", "--clip", "1", "--x", "0", "--y", "0", "--w", "50", "--h", "100",
    ]);
    s.ok(&[
        "effect", "crop", "--clip", "1", "--at", "0.5", "--x", "0", "--y", "0", "--w", "50", "--h",
        "100",
    ]);

    s.export("keyed-contain.mp4");
    assert_eq!(s.frame_count("keyed-contain.mp4"), 30, "1 s at 30 fps");
    // The 320x240 source scales to 180x135 inside the 180x320 canvas, so the
    // top row is a pad bar. Without the fit the pass stretches 320x240 to
    // 180x320 and the corner shows the red band instead.
    let bar = pixel_at(&s, "keyed-contain.mp4", 0, 0, 0);
    assert!(bar.iter().all(|&c| c < 12), "top bar is black: {bar:?}");
    // The keyed window is the left half; the 40 px red band scales to ~45 px
    // of the 180 px window, so x=60 is blue.
    let picture = pixel_at(&s, "keyed-contain.mp4", 0, 60, 160);
    assert!(
        picture[2] > 200 && picture[0] < 60,
        "the keyed window keeps blue picture: {picture:?}"
    );
    // The kept left half stops at half the canvas width; the right side is
    // masked canvas, not a stretched window.
    let masked = pixel_at(&s, "keyed-contain.mp4", 0, 150, 160);
    assert!(
        masked.iter().all(|&c| c < 40),
        "the canvas-space crop masks the right side: {masked:?}"
    );
}

/// Under `cover`, the whole canvas is scaled/cropped; a keyed crop pans the
/// kept band from the left half to the right half and masks the rest of the
/// canvas.
#[test]
fn a_keyed_crop_fills_a_cover_output() {
    let s = Sandbox::new();
    band_source(&s);
    s.ok(&["init", "--force"]);
    s.ok(&["import", "band.mp4"]);
    s.ok(&["add", "band.mp4", "--in", "0", "--out", "1"]);
    s.ok(&[
        "sequence", "derive", "--from", "1", "--name", "Cover", "--size", "640x360", "--fit",
        "cover",
    ]);
    s.ok(&["sequence", "use", "2"]);
    s.ok(&[
        "effect", "crop", "--clip", "1", "--x", "0", "--y", "0", "--w", "50", "--h", "100",
    ]);
    s.ok(&[
        "effect", "crop", "--clip", "1", "--at", "0.5", "--x", "50", "--y", "0", "--w", "50",
        "--h", "100",
    ]);
    s.export("keyed-cover.mp4");

    // The left-half window is the kept canvas half: the red band is on the
    // left, the masked right half is black.
    let band = pixel_at(&s, "keyed-cover.mp4", 0, 50, 180);
    assert!(
        band[0] > 200 && band[2] < 60,
        "the red band is kept: {band:?}"
    );
    let masked = pixel_at(&s, "keyed-cover.mp4", 0, 500, 180);
    assert!(
        masked.iter().all(|&c| c < 40),
        "the masked right half is black: {masked:?}"
    );
    // The key pans to the source's right half: the left is masked and the
    // right half (no red band) is blue.
    let panned = pixel_at(&s, "keyed-cover.mp4", 27, 50, 180);
    assert!(
        panned.iter().all(|&c| c < 40),
        "the panned-away left half is masked: {panned:?}"
    );
    let right = pixel_at(&s, "keyed-cover.mp4", 27, 500, 180);
    assert!(
        right[2] > 200 && right[0] < 60,
        "the panned right window is blue: {right:?}"
    );
}
