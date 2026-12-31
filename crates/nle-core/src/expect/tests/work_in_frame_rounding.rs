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

/// Keyed deliverables compile their passes on a 2x source canvas, so the
/// geometry tracker used by the CV checks must use that same 2x pass rounding
/// (a 50% crop of a 321-px source is 160.5 source pixels, not 1x's 161).
#[test]
fn keyed_geometry_matches_two_x_export_pass_rounding() {
    let keyed = vec![Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 50.0,
        h: 100.0,
        keys: vec![CropKey::of(
            Seconds::from_integer(1),
            0.0,
            0.0,
            50.0,
            100.0,
            Ease::Linear,
        )],
        origin: Seconds::from_integer(0),
    }];
    let scale = crate::expect::geometry::geometry_scale(&keyed);
    assert_eq!(scale, 2, "a keyed clip renders through the 2x stack");
    let chain: Vec<Effect> = Effect::resolved_stack(&keyed, Seconds::from_integer(1))
        .into_iter()
        .map(|effect| effect.to_effect())
        .collect();
    let geometry = crate::timeline::EffectGeometry::scaled(&chain, (321, 241), scale);
    assert_eq!(geometry.visible_scaled(scale), (0.0, 0.0, 160.5, 241.0));
    let one_x = Effect::geometry(&chain, (321, 241));
    assert_eq!(
        one_x.visible(),
        (0, 0, 161, 241),
        "1x rounding is the mismatch this guard prevents"
    );
    let projected = geometry.project_scaled(0.25, 0.25, 0.5, 0.5, scale);
    assert_eq!(projected.0, 80.25);
    assert_eq!(projected.2, 160.5);
}

#[test]
fn work_in_frame_measures_the_padded_frame_under_contain() {
    let mut report = report(&[(150, shot(1, 1))]);
    report.canvas = Some(VideoSettings {
        width: 1280,
        height: 720,
    });
    let expect = range(Expectation::WorkInFrame { margin_pct: 5.0 }, 0, 5);
    let mut project = Project::new();
    project.fps = Some(Seconds::from_integer(30));
    project.video = Some(VideoSettings {
        width: 1280,
        height: 720,
    });
    let probe = crate::testing::Probe::new()
        .size(640, 480)
        .duration("60")
        .build();
    let (asset, _) = project
        .add_asset("/media/4x3.mp4".into(), probe)
        .expect("asset");
    project.timeline.tracks = vec![track(vec![Segment::Clip(Clip {
        effects: vec![Effect::Crop {
            x: 0.0,
            y: 10.0,
            w: 50.0,
            h: 80.0,
            keys: Vec::new(),
            origin: s(0),
        }],
        ..Clip::new(1, asset, s(0), s(10))
    })])];
    report.fit = Fit::Contain;
    let outcome = evaluate(&project, &report, &expect);
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // Stretch keeps the source percentages on the same 4:3-in-16:9 fixture,
    // so the left edge still fails. Cover scales further (2x vs contain's
    // 1.5x) and the same x=0 crop still touches the edge: fail.
    report.fit = Fit::Stretch;
    let outcome = evaluate(&project, &report, &expect);
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));
    report.fit = Fit::Cover;
    let outcome = evaluate(&project, &report, &expect);
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));
}

/// A hand-edited `project.fit`/`project.video` must not move the verdict: the
/// report records what the render actually applied.

#[test]
fn a_cut_pass_window_equals_the_uncut_window_on_the_same_frame() {
    // The CV checks sample `CropPass::window_at`; a right half must expose the
    // same window the un-cut plan does at the authored frame.
    let un_cut = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 50.0,
        h: 100.0,
        keys: vec![key(2, 42.5, 0.0, 50.0, 100.0)],
        origin: Seconds::from_integer(0),
    };
    let cut = Seconds::new(7, 24);
    let Effect::Crop {
        x, y, w, h, keys, ..
    } = un_cut.clone()
    else {
        panic!("crop");
    };
    let cut_effect = Effect::Crop {
        x,
        y,
        w,
        h,
        keys,
        origin: cut,
    };
    let whole_duration = Seconds::from_integer(2);
    for local in [
        Seconds::from_integer(0),
        Seconds::new(1, 24),
        Seconds::new(1, 2),
    ] {
        let whole_at = cut + local;
        let whole = crop_passes(&un_cut, whole_duration)
            .into_iter()
            .rev()
            .find(|pass| pass.render_start <= whole_at)
            .expect("the un-cut plan covers the frame")
            .window_at(whole_at);
        let right = crop_passes(&cut_effect, whole_duration - cut)
            .into_iter()
            .rev()
            .find(|pass| pass.render_start <= local)
            .expect("the cut plan covers the frame")
            .window_at(local);
        assert_eq!(
            right, whole,
            "local {local} samples the same authored frame"
        );
    }
}
