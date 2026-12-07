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

/// A keyed crop's window is the output picture and maps through the sequence
/// fit directly. A 4:3 source in a portrait `contain` canvas gets letterbox
/// bars; the window itself fills the width.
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
    // The window fills the width; there is no black beside it.
    let filled = pixel_at(&s, "keyed-contain.mp4", 0, 150, 160);
    assert!(
        filled[2] > 200 && filled[0] < 60,
        "the keyed window fills the width: {filled:?}"
    );
}
