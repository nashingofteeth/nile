//! Work-in-frame rounding: tiny sources and cover slack.
//!
//! Split from `crop.rs` so the crop-stable/keyed planner tests stay under the
//! line budget.

use super::*;

/// A hand-edited/re-probed 1-pixel asset must not panic the keyed window
/// helper (`clamp(0, dim - 2)` would invert). The defensive 2-px window on the
/// tiny axis is still total and stays within the even source room.
#[test]
fn window_size_pixels_is_total_on_a_tiny_source() {
    for source in [(1, 241), (241, 1)] {
        let (w, h) = window_size_pixels(source, 0.0, 0.0, 80.0, 80.0);
        assert!(w >= 2 && h >= 2, "source {source:?}: {w}x{h}");
        assert!(
            w <= i64::from(source.0).max(2) && h <= i64::from(source.1).max(2),
            "source {source:?}: the window is {w}x{h}"
        );
    }
}

/// FFmpeg rounds the fractional crop coordinate before chroma-aligning it;
/// truncating first would shift an odd .5+ coordinate by two pixels.
#[test]
fn window_start_pixels_rounds_before_aligning() {
    assert_eq!(window_start_pixels((321, 241), 60.4, 0.0), (194, 0));
    assert_eq!(window_start_pixels((321, 241), 60.28, 0.0), (192, 0));
    // 3.6 -> 4 (even), 3.4 -> 3 -> 2.
    assert_eq!(window_start_pixels((10, 10), 36.0, 34.0), (4, 2));
}

/// A static box is exact source pixels, so `cover`'s only error is the fit's
/// canvas rounding. At a 2x upscale, one source pixel is two canvas pixels:
/// the old source-pixel slack admitted a 2-canvas-pixel miss. The top edge
/// sits at `y*2 - 120` on a 720-high canvas; 5% is 36 px.
#[test]
fn work_in_frame_cover_static_rejects_a_two_canvas_pixel_miss() {
    let expect = range(Expectation::WorkInFrame { margin_pct: 5.0 }, 0, 5);
    let mut report = report(&[(150, shot(1, 1))]);
    report.fit = Fit::Cover;
    report.canvas = Some(VideoSettings {
        width: 1280,
        height: 720,
    });
    let crop = |y: f64| Effect::Crop {
        x: 20.0,
        y,
        w: 40.0,
        h: 40.0,
        keys: Vec::new(),
        origin: s(0),
    };

    // 78 source rows -> 78 * 2 - 120 = 36 canvas px: exactly the 5% margin.
    let project = sized_project((640, 480), (1280, 720), vec![crop(78.0 * 100.0 / 480.0)]);
    let outcome = evaluate(&project, &report, &expect);
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // A 481-high source keeps the same 2x cover but puts the centre offset at
    // (962 - 720) / 2 = 121 px, so 78 source rows land at 78 * 2 - 121 = 35
    // canvas px: one canvas pixel inside the 36 px margin. Only the
    // one-canvas-pixel slack passes; zero tolerance would fail it.
    let project = sized_project((640, 481), (1280, 720), vec![crop(78.0 * 100.0 / 481.0)]);
    let outcome = evaluate(&project, &report, &expect);
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // 77 source rows on the 480-high source -> 34 canvas px: two canvas
    // pixels inside, so the one-canvas-pixel slack still fails (a
    // source-pixel slack would pass).
    let project = sized_project((640, 480), (1280, 720), vec![crop(77.0 * 100.0 / 480.0)]);
    let outcome = evaluate(&project, &report, &expect);
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));
}
