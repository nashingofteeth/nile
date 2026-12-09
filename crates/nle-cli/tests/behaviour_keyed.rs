//! Keyed-crop exports: zoom size changes remain one clip at the timeline rate.

mod common;

use common::*;

/// A keyed zoom changes the crop size per frame; the dense pass plan must
/// still encode to one clip at the timeline rate.
#[test]
fn a_keyed_zoom_exports_with_per_frame_sizes() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "1"]);
    s.ok(&[
        "effect", "crop", "--clip", "1", "--x", "0", "--y", "0", "--w", "100", "--h", "100",
    ]);
    s.ok(&[
        "effect", "crop", "--clip", "1", "--at", "0.5", "--x", "25", "--y", "25", "--w", "50",
        "--h", "50",
    ]);
    s.export("keyed-zoom.mp4");
    assert_eq!(s.frame_count("keyed-zoom.mp4"), 30, "1 s at 30 fps");
    let first = s.px_at("keyed-zoom.mp4", 0.0, 160, 120);
    let last = s.px_at("keyed-zoom.mp4", 0.9, 160, 120);
    assert!(
        first[0] > 200 && first[1] < 20,
        "the full red head: {first:?}"
    );
    assert!(
        last[0] > 200 && last[1] < 20,
        "the zoomed red tail: {last:?}"
    );
}

/// A keyed zoom on a speed-changed clip keeps its per-frame passes over the
/// shortened span, and a following cut still exports at the timeline rate.
#[test]
fn a_speed_changed_keyed_zoom_keeps_the_timeline_rate_across_a_cut() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "2"]);
    s.ok(&["speed", "1", "200"]);
    s.ok(&[
        "effect", "crop", "--clip", "1", "--x", "0", "--y", "0", "--w", "100", "--h", "100",
    ]);
    s.ok(&[
        "effect", "crop", "--clip", "1", "--at", "0.5", "--x", "25", "--y", "25", "--w", "50",
        "--h", "50",
    ]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "1"]);
    s.export("keyed-speed.mp4");
    // 2 s at 200% is 1 s on the timeline; the tail adds 1 s. At 30 fps a
    // speed bug would export 3 s (90 frames) instead of 2 s.
    assert_eq!(s.frame_count("keyed-speed.mp4"), 60);
    let head = s.px_at("keyed-speed.mp4", 0.0, 160, 120);
    assert!(
        head[0] > 200 && head[1] < 20,
        "the fast keyed head: {head:?}"
    );
}

/// A keyed zoom on a clip with a non-zero source in-point must not leave a
/// PTS gap before the next cut (the Kumquat 9:16 composite failure).
#[test]
fn a_keyed_zoom_off_a_source_in_point_has_no_pts_gap() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "2", "--out", "3"]);
    s.ok(&[
        "effect", "crop", "--clip", "1", "--x", "0", "--y", "0", "--w", "100", "--h", "100",
    ]);
    s.ok(&[
        "effect", "crop", "--clip", "1", "--at", "0.5", "--x", "25", "--y", "25", "--w", "50",
        "--h", "50",
    ]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "1"]);
    s.export("keyed-offset.mp4");
    assert_eq!(s.frame_count("keyed-offset.mp4"), 60);
    assert!(
        s.max_pts_gap("keyed-offset.mp4") <= 1.0 / 30.0 + 0.001,
        "PTS gap: {}",
        s.max_pts_gap("keyed-offset.mp4")
    );
}
