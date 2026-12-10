//! Behaviour: a still image goes on the timeline as a clip and renders.
//!
//! The image is looped into frames for the clip's length, so there is no
//! pre-burned video step: `nile add still.png` appends a five-second clip and
//! the export (and the preview proxy) show it for that span.

mod common;

use common::*;
use std::process::Command;

#[test]
fn an_image_clip_keeps_its_default_five_seconds() {
    let s = Sandbox::new();
    let status = Command::new("ffmpeg")
        .current_dir(s.path())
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
            "still.png",
        ])
        .status()
        .expect("ffmpeg");
    assert!(status.success(), "generate still.png");

    s.ok(&["init"]);
    s.ok(&["add", "still.png"]);
    s.export("still.mp4");
    s.assert_dur("still.mp4", 5.0, "the default still length");
    s.assert_px("still.mp4", 1.0, RED, "the image at the head");
    s.assert_px("still.mp4", 4.5, RED, "and held to the end");
}

#[test]
fn an_explicit_out_point_sets_the_still_length() {
    let s = Sandbox::new();
    let status = Command::new("ffmpeg")
        .current_dir(s.path())
        .args([
            "-y",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=green:s=320x240:d=1",
            "-frames:v",
            "1",
            "still.png",
        ])
        .status()
        .expect("ffmpeg");
    assert!(status.success(), "generate still.png");

    s.ok(&["init"]);
    s.ok(&["add", "still.png", "--out", "2.0"]);
    s.export("still.mp4");
    s.assert_dur("still.mp4", 2.0, "--out sets the still length");
    s.assert_px("still.mp4", 1.0, GREEN, "the image fills the frame");
}

#[test]
fn an_image_is_proxied_for_the_monitor() {
    let s = Sandbox::new();
    let status = Command::new("ffmpeg")
        .current_dir(s.path())
        .args([
            "-y",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:s=320x240:d=1",
            "-frames:v",
            "1",
            "still.png",
        ])
        .status()
        .expect("ffmpeg");
    assert!(status.success(), "generate still.png");

    s.ok(&["init"]);
    s.ok(&["add", "still.png"]);
    // `edl://` cannot hold a still for five seconds, so the monitor gets a
    // looped proxy video instead of the raw image.
    let edl = s.ok(&["edl"]);
    assert!(edl.contains("/cache/proxy/"), "the still is proxied: {edl}");
    assert!(
        !edl.contains("still.png"),
        "the raw image is not an EDL entry: {edl}"
    );
}

#[test]
fn a_jpeg_still_also_gets_the_default_length() {
    let s = Sandbox::new();
    let status = Command::new("ffmpeg")
        .current_dir(s.path())
        .args([
            "-y",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=green:s=320x240:d=1",
            "-frames:v",
            "1",
            "still.jpg",
        ])
        .status()
        .expect("ffmpeg");
    assert!(status.success(), "generate still.jpg");

    s.ok(&["init"]);
    // A JPEG probe reports a 0.04 s `image2` duration; the clip must still
    // use the five-second still default, not that one frame.
    s.ok(&["add", "still.jpg"]);
    s.export("still.mp4");
    s.assert_dur("still.mp4", 5.0, "a JPEG still keeps the default length");
    s.assert_px("still.mp4", 3.0, GREEN, "and holds the picture");
}
