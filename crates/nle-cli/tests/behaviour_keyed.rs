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
