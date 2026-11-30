//! Work-in-frame rounding: rendered even windows, tiny sources, cover slack.
//!
//! Split from `crop.rs` so the crop-stable/keyed planner tests stay under the
//! line budget.

use super::*;

/// A keyed window's width/height are what `crop=pw:ph` actually renders, and
/// its fractional x/y only need the one source pixel ffmpeg's round/clamp can
/// move. 321x241 makes both effects visible: 50% rounds to an odd 161/121 and
/// the even quantizer renders 160/120, while 4.8% is under the 5% margin by
/// less than a pixel.
#[test]
fn work_in_frame_uses_the_rendered_even_window_and_one_pixel_slack() {
    let keyed = |x: f64, y: f64, w: f64, h: f64| Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![key(0, x, y, w, h)],
        origin: s(0),
    };
    let expect = range(Expectation::WorkInFrame { margin_pct: 5.0 }, 0, 5);
    let run = |fit: Fit, canvas: Option<VideoSettings>, effect: Effect| {
        let project = sized_project((321, 241), (640, 480), vec![effect]);
        let mut report = report(&[(150, shot(1, 1))]);
        report.fit = fit;
        report.canvas = canvas;
        evaluate(&project, &report, &expect)
    };
    let fits = [
        (Fit::Stretch, None),
        (
            Fit::Contain,
            Some(VideoSettings {
                width: 640,
                height: 480,
            }),
        ),
    ];

    for (fit, canvas) in &fits {
        // 4.8% of 321 is 15.408 px: 0.642 px inside the required 16.05 px.
        let outcome = run(*fit, canvas.clone(), keyed(4.8, 20.0, 50.0, 50.0));
        assert_eq!(
            outcome.result,
            CheckResult::Pass,
            "left {fit:?}: {outcome:?}"
        );

        // 4.377% is 14.05 px, two pixels inside: the slack is one, so it fails.
        let outcome = run(*fit, canvas.clone(), keyed(4.377, 20.0, 50.0, 50.0));
        assert_eq!(
            outcome.result,
            CheckResult::Fail,
            "left {fit:?}: {outcome:?}"
        );
        assert!(outcome.detail.unwrap().contains("margin"), "left {fit:?}");

        // Authored right 45.2 + 50.3 = 95.5 is past the 95% limit, but the
        // rendered even width is 160/321 = 49.844%, so the right edge is
        // 95.044% and the one-pixel slack passes.
        let outcome = run(*fit, canvas.clone(), keyed(45.2, 20.0, 50.3, 50.0));
        assert_eq!(
            outcome.result,
            CheckResult::Pass,
            "right {fit:?}: {outcome:?}"
        );

        // 46.0 + the rendered 49.844% = 95.844%, ~2.7 px outside: fail.
        let outcome = run(*fit, canvas.clone(), keyed(46.0, 20.0, 50.3, 50.0));
        assert_eq!(
            outcome.result,
            CheckResult::Fail,
            "right {fit:?}: {outcome:?}"
        );
        assert!(outcome.detail.unwrap().contains("margin"), "right {fit:?}");

        // The 241-px height has the same boundary on the bottom edge: the
        // authored 45.2 + 50.3 = 95.5 fails, the rendered even height 120/241
        // = 49.793% gives 94.993%, and the one-pixel slack passes.
        let outcome = run(*fit, canvas.clone(), keyed(20.0, 45.2, 50.0, 50.3));
        assert_eq!(
            outcome.result,
            CheckResult::Pass,
            "bottom {fit:?}: {outcome:?}"
        );

        // 46.0 + 49.793% = 95.793%, ~1.9 px outside: fail.
        let outcome = run(*fit, canvas.clone(), keyed(20.0, 46.0, 50.0, 50.3));
        assert_eq!(
            outcome.result,
            CheckResult::Fail,
            "bottom {fit:?}: {outcome:?}"
        );
        assert!(outcome.detail.unwrap().contains("margin"), "bottom {fit:?}");
    }
}

/// A hand-edited/re-probed 1-pixel asset must not panic the keyed window
/// helper (`clamp(0, dim - 2)` would invert). The defensive 2-px window on the
/// tiny axis makes the box overrun the frame, so both branches fail the margin.
#[test]
fn window_size_pixels_is_total_on_a_tiny_source() {
    let effect = |keyed: bool| {
        if keyed {
            Effect::Crop {
                x: 0.0,
                y: 0.0,
                w: 100.0,
                h: 100.0,
                keys: vec![key(0, 0.0, 0.0, 80.0, 80.0)],
                origin: s(0),
            }
        } else {
            Effect::Crop {
                x: 0.0,
                y: 0.0,
                w: 80.0,
                h: 80.0,
                keys: Vec::new(),
                origin: s(0),
            }
        }
    };
    let expect = range(Expectation::WorkInFrame { margin_pct: 5.0 }, 0, 5);
    for source in [(1, 241), (241, 1)] {
        for keyed in [false, true] {
            let project = sized_project(source, (640, 480), vec![effect(keyed)]);
            let report = report(&[(150, shot(1, 1))]);
            let outcome = evaluate(&project, &report, &expect);
            assert_eq!(
                outcome.result,
                CheckResult::Fail,
                "source {source:?} keyed {keyed}: {outcome:?}"
            );
            assert!(
                outcome.detail.unwrap().contains("margin"),
                "source {source:?} keyed {keyed}: the 2-px window overruns"
            );
        }
    }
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
