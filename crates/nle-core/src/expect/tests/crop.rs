use super::*;

#[test]
fn crop_stable_passes_a_static_window_and_a_slow_pan() {
    let report = report(&[(150, shot(1, 1))]);
    let expect = Expectation::CropStable {
        max_move_pct_per_sec: 25.0,
        hold_size: true,
    };
    let static_crop = project_with(vec![track(vec![clip_with(vec![crop(Vec::new())])])]);
    let outcome = evaluate(&static_crop, &report, &range(expect.clone(), 0, 5));
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // 10 → 20 percent over two seconds is 5 %/s.
    let pan = project_with(vec![track(vec![clip_with(vec![crop(vec![
        key(0, 10.0, 10.0, 80.0, 80.0),
        key(2, 20.0, 10.0, 80.0, 80.0),
    ])])])]);
    let outcome = evaluate(&pan, &report, &range(expect, 0, 5));
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
}

#[test]
fn crop_stable_reads_the_authored_interpolation_rate() {
    let expect = Expectation::CropStable {
        max_move_pct_per_sec: 3.0,
        hold_size: true,
    };
    let report = report(&[(300, shot(1, 1))]);
    // Key 20 is past the 10 s clip end: the pass still ramps over the
    // authored 1→20 spacing, so 70 % / 19 s ≈ 3.68 %/s, not a 70 / 9
    // stretched 7.78 %/s.
    let moving = project_with(vec![track(vec![clip_with(vec![Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![key(1, 0.0, 0.0, 10.0, 10.0), key(20, 70.0, 0.0, 10.0, 10.0)],
        origin: Seconds::from_integer(0),
    }])])]);
    let outcome = evaluate(&moving, &report, &range(expect.clone(), 1, 10));
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    let detail = outcome.detail.unwrap();
    assert!(detail.contains("3.68 %/s"), "{detail}");
    assert!(
        detail.contains("1..10 s"),
        "the message names the clip end, not the past-end key: {detail}"
    );

    // A lone past-end key defines the head ramp over 0→20 (3.5 %/s), not a
    // held base; the pass still stops rendering at 10 s.
    let lone = project_with(vec![track(vec![clip_with(vec![Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![key(20, 70.0, 0.0, 10.0, 10.0)],
        origin: Seconds::from_integer(0),
    }])])]);
    let outcome = evaluate(&lone, &report, &range(expect, 0, 10));
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    let detail = outcome.detail.unwrap();
    assert!(detail.contains("3.50 %/s"), "{detail}");
    assert!(detail.contains("0..10 s"), "{detail}");
}

#[test]
fn crop_stable_fails_a_fast_pan_and_a_size_change() {
    let expecting = Expectation::CropStable {
        max_move_pct_per_sec: 25.0,
        hold_size: true,
    };
    let fast = project_with(vec![track(vec![clip_with(vec![crop(vec![
        key(0, 10.0, 10.0, 80.0, 80.0),
        key(1, 50.0, 10.0, 80.0, 80.0),
    ])])])]);
    let report = report(&[(150, shot(1, 1))]);
    let outcome = evaluate(&fast, &report, &range(expecting.clone(), 0, 5));
    assert_eq!(outcome.result, CheckResult::Fail);
    assert!(outcome.detail.unwrap().contains("40.00 %/s"));

    let grows = project_with(vec![track(vec![clip_with(vec![crop(vec![
        key(0, 10.0, 10.0, 80.0, 80.0),
        key(2, 10.0, 10.0, 60.0, 80.0),
    ])])])]);
    let outcome = evaluate(&grows, &report, &range(expecting, 0, 5));
    assert_eq!(outcome.result, CheckResult::Fail, "hold_size");
    assert!(outcome.detail.unwrap().contains("hold_size"));

    let free = Expectation::CropStable {
        max_move_pct_per_sec: 25.0,
        hold_size: false,
    };
    let outcome = evaluate(&grows, &report, &range(free, 0, 5));
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
}

#[test]
fn work_in_frame_passes_inside_the_margin_and_fails_outside_it() {
    let report = report(&[(150, shot(1, 1))]);
    let inside = with_crop(crop(Vec::new())); // x10 y10 w80 h80
    let outcome = evaluate(
        &inside,
        &report,
        &range(Expectation::WorkInFrame { margin_pct: 5.0 }, 0, 5),
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    let outside = with_crop(Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 80.0,
        h: 80.0,
        keys: Vec::new(),
        origin: Seconds::from_integer(0),
    });
    let outcome = evaluate(
        &outside,
        &report,
        &range(Expectation::WorkInFrame { margin_pct: 5.0 }, 0, 5),
    );
    assert_eq!(outcome.result, CheckResult::Fail);
    assert!(outcome.detail.unwrap().contains("margin"));
}

#[test]
fn work_in_frame_models_cover_on_an_equal_aspect_fixture() {
    let mut report = report(&[(150, shot(1, 1))]);
    report.canvas = Some(VideoSettings {
        width: 1920,
        height: 1080,
    });
    let expect = range(Expectation::WorkInFrame { margin_pct: 5.0 }, 0, 5);
    // A top-left 80% box touches the left/top edges. The fixture's asset and
    // canvas are both 16:9, so `cover` is a no-op here and keeps the same
    // verdict as the other fits; the real centre-crop is the next test.
    let project = with_crop(Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 80.0,
        h: 80.0,
        keys: Vec::new(),
        origin: s(0),
    });

    for fit in [Fit::Stretch, Fit::Contain, Fit::Cover] {
        report.fit = fit;
        let outcome = evaluate(&project, &report, &expect);
        assert_eq!(outcome.result, CheckResult::Fail, "{fit:?}: {outcome:?}");
        assert!(outcome.detail.unwrap().contains("margin"), "{fit:?}");
    }
}

/// A 16:9 source in a 4:3 canvas is scaled to fill and centre-cropped: the
/// left/right 12.5% bands are gone. A static box in the kept centre keeps its
/// margin; a box wholly in a hidden band has no picture left and fails; a box
/// straddling the cut is clipped to the canvas edge and fails the margin.
#[test]
fn work_in_frame_centre_crops_the_source_under_cover() {
    let expect = range(Expectation::WorkInFrame { margin_pct: 5.0 }, 0, 5);
    let mut report = report(&[(150, shot(1, 1))]);
    report.fit = Fit::Cover;
    report.canvas = Some(VideoSettings {
        width: 640,
        height: 480,
    });
    let crop = |x: f64, y: f64, w: f64, h: f64| Effect::Crop {
        x,
        y,
        w,
        h,
        keys: Vec::new(),
        origin: s(0),
    };

    // Source x 20..70 → canvas x 10..76.7, y 20..70 → 20..70: inside.
    let project = sized_project((1280, 720), (640, 480), vec![crop(20.0, 20.0, 50.0, 50.0)]);
    let outcome = evaluate(&project, &report, &expect);
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // Source x 0..10 (0..12.5%): wholly in the hidden left band.
    let project = sized_project((1280, 720), (640, 480), vec![crop(0.0, 20.0, 10.0, 50.0)]);
    let outcome = evaluate(&project, &report, &expect);
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    let detail = outcome.detail.unwrap();
    assert!(detail.contains("no picture"), "{detail}");

    // Source x 5..25 straddles the cut: the visible half starts at 0.
    let project = sized_project((1280, 720), (640, 480), vec![crop(5.0, 20.0, 20.0, 50.0)]);
    let outcome = evaluate(&project, &report, &expect);
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(
        outcome.detail.unwrap().contains("margin"),
        "a clipped box loses the margin"
    );
}

/// A keyed crop is a canvas-space window like a static crop: it is placed on
/// the source canvas first and the sequence fit then maps that canvas, so
/// `cover` centre-crops the source canvas and can cut a window in a hidden
/// band.
#[test]
fn a_keyed_crop_is_a_canvas_space_window_under_every_fit() {
    let expect = range(Expectation::WorkInFrame { margin_pct: 5.0 }, 0, 5);
    let mut report = report(&[(150, shot(1, 1))]);
    report.canvas = Some(VideoSettings {
        width: 640,
        height: 480,
    });
    let keyed = |x: f64, y: f64, w: f64, h: f64| Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![key(0, x, y, w, h)],
        origin: s(0),
    };
    let cases = [
        (Fit::Stretch, (20.0, 20.0, 50.0, 50.0), CheckResult::Pass),
        (Fit::Stretch, (0.0, 20.0, 10.0, 50.0), CheckResult::Fail),
        (Fit::Stretch, (5.0, 20.0, 20.0, 50.0), CheckResult::Pass),
        (Fit::Contain, (20.0, 20.0, 50.0, 50.0), CheckResult::Pass),
        (Fit::Contain, (0.0, 20.0, 10.0, 50.0), CheckResult::Fail),
        (Fit::Contain, (5.0, 20.0, 20.0, 50.0), CheckResult::Pass),
        (Fit::Cover, (20.0, 20.0, 50.0, 50.0), CheckResult::Pass),
        (Fit::Cover, (0.0, 20.0, 10.0, 50.0), CheckResult::Fail),
        (Fit::Cover, (5.0, 20.0, 20.0, 50.0), CheckResult::Fail),
    ];
    for (fit, (x, y, w, h), expected) in cases {
        report.fit = fit;
        let project = sized_project((1280, 720), (640, 480), vec![keyed(x, y, w, h)]);
        let outcome = evaluate(&project, &report, &expect);
        assert_eq!(
            outcome.result, expected,
            "{fit:?} ({x}, {y}, {w}, {h}): {outcome:?}"
        );
    }
}

#[test]
fn work_in_frame_accepts_a_cover_reframe_stack_at_zero_margin() {
    // The clip expert's portrait stack maps the 9:16 source window onto the
    // whole cover output, so the visible picture fills the frame: margin 0
    // passes (a positive margin flags the full-bleed edge, as for any crop).
    let effects = vec![
        Effect::Crop {
            x: 0.0,
            y: 0.0,
            w: 42.1875,
            h: 100.0,
            keys: Vec::new(),
            origin: s(0),
        },
        Effect::offset(28.90625, 0.0),
        Effect::scale(102.962_96, 102.962_96),
    ];
    let project = sized_project((320, 240), (1080, 1920), effects);
    let mut report = report(&[(150, shot(1, 1))]);
    report.fit = Fit::Cover;
    report.canvas = Some(VideoSettings {
        width: 1080,
        height: 1920,
    });
    let outcome = evaluate(
        &project,
        &report,
        &range(Expectation::WorkInFrame { margin_pct: 0.0 }, 0, 5),
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
    let outcome = evaluate(
        &project,
        &report,
        &range(Expectation::WorkInFrame { margin_pct: 5.0 }, 0, 5),
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));
}

/// A hand-edited `project.fit`/`project.video` must not move the verdict: the
/// report records what the render actually applied.
#[test]
fn work_in_frame_reads_the_fit_from_the_report_not_the_project() {
    let expect = range(Expectation::WorkInFrame { margin_pct: 5.0 }, 0, 5);
    let mut report = report(&[(150, shot(1, 1))]);
    report.fit = Fit::Contain;
    report.canvas = Some(VideoSettings {
        width: 1280,
        height: 720,
    });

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
    // The project lies: a different fit and canvas than the report's render.
    project.fit = Fit::Stretch;
    project.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    let outcome = evaluate(&project, &report, &expect);
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // Flip the lie: a stretch render is judged as stretch even when the
    // project now claims contain.
    report.fit = Fit::Stretch;
    project.fit = Fit::Contain;
    project.video = Some(VideoSettings {
        width: 1280,
        height: 720,
    });
    let outcome = evaluate(&project, &report, &expect);
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));
}

#[test]
fn work_in_frame_geometry_without_a_canvas_is_unverifiable() {
    // The report is the render's own account; a hand-built report with a fit
    // that needs the canvas but no canvas must not fall back to the project's
    // (possibly edited) size. Both static and keyed crops are canvas-space
    // windows now, so both refuse without a canvas under contain/cover.
    let expect = range(Expectation::WorkInFrame { margin_pct: 5.0 }, 0, 5);
    let mut report = report(&[(150, shot(1, 1))]);
    let static_crop = with_crop(crop(Vec::new()));
    let keyed = with_crop(crop(vec![key(0, 10.0, 10.0, 50.0, 50.0)]));

    for fit in [crate::Fit::Contain, crate::Fit::Cover] {
        report.fit = fit;
        for project in [&static_crop, &keyed] {
            let outcome = evaluate(project, &report, &expect);
            assert_eq!(
                outcome.result,
                CheckResult::Unverifiable,
                "{fit:?}: {outcome:?}"
            );
            assert!(
                outcome.detail.unwrap().contains("report carries no canvas"),
                "{fit:?}: the detail says to re-export"
            );
        }
    }
}

#[test]
fn work_in_frame_judges_only_a_clip_that_constrains_the_picture() {
    let report = report(&[(150, shot(1, 1))]);
    let expect = range(Expectation::WorkInFrame { margin_pct: 5.0 }, 0, 5);

    // No crop/scale/offset: the source fills the frame by definition, so
    // the margin rule has nothing to judge.
    let plain = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let outcome = evaluate(&plain, &report, &expect);
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // A 200% zoom clips back to the full canvas: the picture touches
    // every edge.
    let zoomed = project_with(vec![track(vec![clip_with(vec![Effect::scale(
        200.0, 200.0,
    )])])]);
    let outcome = evaluate(&zoomed, &report, &expect);
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));
}

#[test]
fn work_in_frame_composes_static_scale_and_offset() {
    let report = report(&[(150, shot(1, 1))]);
    let expect = |margin| range(Expectation::WorkInFrame { margin_pct: margin }, 0, 5);

    // A 10% crop shrunk to 50% leaves a 30% margin on every side.
    let shrunk = project_with(vec![track(vec![clip_with(vec![
        crop(Vec::new()),
        Effect::scale(50.0, 50.0),
    ])])]);
    let outcome = evaluate(&shrunk, &report, &expect(5.0));
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // A small offset on that inset picture still keeps every margin.
    let shifted = project_with(vec![track(vec![clip_with(vec![
        crop(Vec::new()),
        Effect::scale(50.0, 50.0),
        Effect::offset(10.0, 0.0),
    ])])]);
    let outcome = evaluate(&shifted, &report, &expect(5.0));
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // An offset that pushes the picture to the edge loses its margin.
    let pushed = project_with(vec![track(vec![clip_with(vec![Effect::offset(
        50.0, 0.0,
    )])])]);
    let outcome = evaluate(&pushed, &report, &expect(5.0));
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
}

#[test]
fn work_in_frame_composes_a_keyed_crop_with_other_effects() {
    // A keyed crop is an ordinary stack entry: the 80% window shrunk to 50%
    // leaves a 30% margin on every side, and a keyed colour effect does not
    // change the geometry.
    let report = report(&[(150, shot(1, 1))]);
    let eq = Effect::Eq {
        brightness: 0.0,
        contrast: 1.0,
        saturation: 1.0,
        keys: vec![EqKey::new(
            s(1),
            Ease::Linear,
            EqParams {
                brightness: 0.3,
                contrast: 1.1,
                saturation: 0.9,
                temperature: 6500.0,
                tint: 0.0,
                highlights: 0.0,
                shadows: 0.0,
            },
        )],
        origin: s(0),
        temperature: 6500.0,
        tint: 0.0,
        highlights: 0.0,
        shadows: 0.0,
    };
    let project = project_with(vec![track(vec![clip_with(vec![
        crop(vec![key(0, 10.0, 10.0, 80.0, 80.0)]),
        Effect::scale(50.0, 50.0),
        eq,
    ])])]);
    let outcome = evaluate(
        &project,
        &report,
        &range(Expectation::WorkInFrame { margin_pct: 5.0 }, 0, 5),
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
}

#[test]
fn work_in_frame_resolves_a_keyed_crop_and_colour_across_frames() {
    // Early frames keep the inset window inside the margin; once the keyed
    // crop reaches the top-left corner the same clip fails, even with a keyed
    // eq in the stack.
    let report = report(&[(90, shot(1, 1))]);
    let eq = Effect::Eq {
        brightness: 0.0,
        contrast: 1.0,
        saturation: 1.0,
        keys: vec![EqKey::new(
            s(2),
            Ease::Smoothstep,
            EqParams {
                brightness: -0.1,
                contrast: 1.3,
                saturation: 0.7,
                temperature: 6500.0,
                tint: 0.0,
                highlights: 0.0,
                shadows: 0.0,
            },
        )],
        origin: s(0),
        temperature: 6500.0,
        tint: 0.0,
        highlights: 0.0,
        shadows: 0.0,
    };
    let project = project_with(vec![track(vec![clip_with(vec![
        crop(vec![
            key(0, 10.0, 10.0, 80.0, 80.0),
            key(2, 0.0, 0.0, 50.0, 50.0),
        ]),
        eq,
    ])])]);
    let expect = Expectation::WorkInFrame { margin_pct: 5.0 };
    let outcome = evaluate(&project, &report, &range(expect.clone(), 0, 1));
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
    let outcome = evaluate(&project, &report, &range(expect, 2, 3));
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));
}

#[test]
fn work_in_frame_resolves_keyed_offset_geometry() {
    // Before the key the picture is full-bleed (a no-op chain passes); after
    // the offset it slides right and touches the right edge, losing the margin.
    let project = project_with(vec![track(vec![clip_with(vec![Effect::Offset {
        x: 0.0,
        y: 0.0,
        keys: vec![OffsetKey::new(
            s(1),
            Ease::Linear,
            OffsetParams { x: 10.0, y: 0.0 },
        )],
        origin: s(0),
    }])])]);
    let report = report(&[(150, shot(1, 1))]);
    let outcome = evaluate(
        &project,
        &report,
        &point(Expectation::WorkInFrame { margin_pct: 5.0 }, 0),
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
    let outcome = evaluate(
        &project,
        &report,
        &range(Expectation::WorkInFrame { margin_pct: 5.0 }, 1, 2),
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));
}

#[test]
fn work_in_frame_checks_a_point_anchor() {
    let report = report(&[(150, shot(1, 1))]);
    let outside = with_crop(Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 50.0,
        h: 50.0,
        keys: Vec::new(),
        origin: Seconds::from_integer(0),
    });
    let outcome = evaluate(
        &outside,
        &report,
        &point(Expectation::WorkInFrame { margin_pct: 5.0 }, 1),
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");

    let inside = with_crop(crop(Vec::new())); // 10,10,80,80
    let outcome = evaluate(
        &inside,
        &report,
        &point(Expectation::WorkInFrame { margin_pct: 5.0 }, 1),
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
}

#[test]
fn a_blend_span_has_nothing_to_check_for_work_in_frame() {
    let project = with_crop(crop(Vec::new()));
    let report = report(&[(150, blend(7, Some(1), None))]);
    let outcome = evaluate(
        &project,
        &report,
        &range(Expectation::WorkInFrame { margin_pct: 5.0 }, 0, 5),
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
}

#[test]
fn a_crop_outside_the_anchor_is_not_checked() {
    // The clip pans too fast, but only after 4 s; the anchor ends at 2 s.
    let project = with_crop(crop(vec![
        key(4, 10.0, 10.0, 80.0, 80.0),
        key(6, 90.0, 10.0, 5.0, 80.0),
    ]));
    let report = report(&[(150, shot(1, 1))]);
    let outcome = evaluate(
        &project,
        &report,
        &range(
            Expectation::CropStable {
                max_move_pct_per_sec: 5.0,
                hold_size: false,
            },
            0,
            2,
        ),
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
}

#[test]
fn crop_stable_accounts_for_a_smoothstep_peak() {
    // 24 % over 2 s averages 12 %/s, under a 15 %/s budget — but smoothstep
    // peaks at 1.5x, 18 %/s, so the check must fail.
    let report = report(&[(300, shot(1, 1))]);
    let mut slow = key(0, 10.0, 10.0, 60.0, 80.0);
    let mut fast = key(2, 34.0, 10.0, 60.0, 80.0);
    fast.ease = Ease::Smoothstep;
    slow.ease = Ease::Linear;
    let project = project_with(vec![track(vec![clip_with(vec![crop(vec![slow, fast])])])]);
    let outcome = evaluate(
        &project,
        &report,
        &range(
            Expectation::CropStable {
                max_move_pct_per_sec: 15.0,
                hold_size: false,
            },
            0,
            2,
        ),
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(
        outcome.detail.clone().unwrap().contains("18.00 %/s"),
        "{outcome:?}"
    );
}

#[test]
fn crop_stable_refuses_duplicate_crop_effects() {
    let slow = crop(vec![
        key(0, 10.0, 10.0, 80.0, 80.0),
        key(2, 10.0, 10.0, 80.0, 80.0),
    ]);
    let fast = crop(vec![
        key(0, 10.0, 10.0, 80.0, 80.0),
        key(1, 50.0, 10.0, 80.0, 80.0),
    ]);
    let project = project_with(vec![track(vec![clip_with(vec![slow, fast])])]);
    let report = report(&[(150, shot(1, 1))]);
    let expect = Expectation::CropStable {
        max_move_pct_per_sec: 25.0,
        hold_size: true,
    };
    let outcome = evaluate(&project, &report, &range(expect, 0, 5));
    assert_eq!(outcome.result, CheckResult::Fail);
    let detail = outcome.detail.clone().unwrap();
    assert!(detail.contains("multiple crop effects"), "{outcome:?}");
}

#[test]
fn crop_stable_handles_an_unrepresentable_key_span() {
    // Validated keys can sit at 1/i64::MAX and i64::MAX: their exact span
    // overflows Ratio<i64>. The check must answer unverifiable instead of
    // panicking in unchecked subtraction.
    let tiny = Seconds::new(1, i64::MAX);
    let huge = Seconds::from_integer(i64::MAX);
    let effect = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![
            // The first key matches the base so the tiny head ramp is a
            // zero-move pass and the huge key span is what gets judged.
            CropKey::of(tiny, 0.0, 0.0, 80.0, 80.0, Ease::Linear),
            CropKey::of(huge, 20.0, 0.0, 80.0, 80.0, Ease::Linear),
        ],
        origin: Seconds::from_integer(0),
    };
    let project = project_with(vec![track(vec![clip_with(vec![effect])])]);
    assert!(
        project.validate().is_ok(),
        "the hostile fixture is valid: {:?}",
        project.validate()
    );
    let report = report(&[(150, shot(1, 1))]);
    let expect = Expectation::CropStable {
        max_move_pct_per_sec: 25.0,
        hold_size: true,
    };
    let outcome = evaluate(&project, &report, &range(expect, 0, 5));
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    assert!(
        outcome.detail.unwrap().contains("too large to represent"),
        "the detail names the unrepresentable span"
    );
}

#[test]
fn work_in_frame_accounts_for_adjustment_geometry() {
    let mut report = report(&[(150, shot(1, 1))]);
    report.canvas = Some(VideoSettings {
        width: 1920,
        height: 1080,
    });
    let expect = range(Expectation::WorkInFrame { margin_pct: 5.0 }, 0, 5);
    let run = |effects: Vec<Effect>, fit: Fit, canvas: Option<VideoSettings>| {
        let mut report = report.clone();
        report.fit = fit;
        report.canvas = canvas;
        let adjustment = Segment::Adjustment(crate::timeline::AdjustmentSegment {
            id: 50,
            duration: s(10),
            effects,
        });
        let project = project_with(vec![track(vec![clip(1, 1, 10)]), track(vec![adjustment])]);
        evaluate(&project, &report, &expect)
    };
    let canvas = Some(VideoSettings {
        width: 1920,
        height: 1080,
    });

    // The adjustment crop insets the composite evenly: inside the margin.
    let outcome = run(
        vec![Effect::crop(10.0, 10.0, 80.0, 80.0)],
        Fit::Stretch,
        canvas.clone(),
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
    // An edge crop moves the delivered picture onto the canvas edge and fails,
    // even though the underlying clip itself has no effects.
    let outcome = run(
        vec![Effect::crop(0.0, 0.0, 50.0, 100.0)],
        Fit::Stretch,
        canvas.clone(),
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));
    // Adjustment scale/offset/matte compose in output canvas pixels too.
    let outcome = run(
        vec![Effect::scale(50.0, 50.0)],
        Fit::Stretch,
        canvas.clone(),
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
    let outcome = run(
        vec![Effect::offset(50.0, 0.0)],
        Fit::Stretch,
        canvas.clone(),
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));
    let outcome = run(
        vec![Effect::matte(25.0, 25.0, 50.0, 50.0, 0.0)],
        Fit::Stretch,
        canvas.clone(),
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
    let outcome = run(
        vec![Effect::matte(0.0, 0.0, 50.0, 50.0, 0.0)],
        Fit::Stretch,
        canvas,
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));

    // Cover and contain still fit first, then the adjustment applies on the
    // fitted output; without the report canvas the adjustment is unverifiable.
    let cover_canvas = Some(VideoSettings {
        width: 640,
        height: 480,
    });
    let outcome = run(
        vec![Effect::crop(10.0, 10.0, 80.0, 80.0)],
        Fit::Cover,
        cover_canvas.clone(),
    );
    assert_eq!(outcome.result, CheckResult::Pass, "cover: {outcome:?}");
    let outcome = run(
        vec![Effect::crop(0.0, 0.0, 50.0, 100.0)],
        Fit::Cover,
        cover_canvas,
    );
    assert_eq!(outcome.result, CheckResult::Fail, "cover: {outcome:?}");
    let outcome = run(
        vec![Effect::crop(10.0, 10.0, 80.0, 80.0)],
        Fit::Stretch,
        None,
    );
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("canvas"));
}

#[test]
fn work_in_frame_tracks_adjustment_geometry_on_the_canvas() {
    let mut report = report(&[(150, shot(1, 1))]);
    report.canvas = Some(VideoSettings {
        width: 1920,
        height: 1080,
    });
    let expect = range(Expectation::WorkInFrame { margin_pct: 5.0 }, 0, 5);
    let run = |clip_effects: Vec<Effect>, adjustment_effects: Vec<Effect>| {
        let adjustment = Segment::Adjustment(crate::timeline::AdjustmentSegment {
            id: 50,
            duration: s(10),
            effects: adjustment_effects,
        });
        let project = project_with(vec![
            track(vec![clip_with(clip_effects)]),
            track(vec![adjustment]),
        ]);
        evaluate(&project, &report, &expect)
    };
    let clip_crop = |x: f64, y: f64, w: f64, h: f64| Effect::Crop {
        x,
        y,
        w,
        h,
        keys: Vec::new(),
        origin: s(0),
    };

    // The clip occupies canvas x 1152..1920; the adjustment crops the full
    // canvas to x 0..960, so their delivered intersection is empty.
    let outcome = run(
        vec![clip_crop(60.0, 20.0, 40.0, 60.0)],
        vec![Effect::crop(0.0, 0.0, 50.0, 100.0)],
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("no picture left"));

    // The clip occupies canvas x 384..1152; the adjustment offset moves the
    // full canvas 25% left (dx -480), pushing the clip onto the left edge.
    // Applying the offset relative to the clip box instead would leave a 5%
    // margin and wrongly pass.
    let outcome = run(
        vec![clip_crop(20.0, 20.0, 40.0, 60.0)],
        vec![Effect::offset(-25.0, 0.0)],
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));

    // The adjustment scale shrinks the full canvas about its centre; the clip
    // box maps into the scaled canvas and keeps the margin.
    let outcome = run(
        vec![clip_crop(20.0, 20.0, 40.0, 60.0)],
        vec![Effect::scale(50.0, 50.0)],
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // The adjustment matte is relative to the full canvas (window 0..960 by
    // 0..540); its intersection with the clip stays inside the margin.
    // Applying it to the clip box would put the matte on the clip's left/top
    // edge and wrongly fail.
    let outcome = run(
        vec![clip_crop(20.0, 20.0, 40.0, 60.0)],
        vec![Effect::matte(0.0, 0.0, 50.0, 50.0, 0.0)],
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
}

#[test]
fn crop_stable_refuses_a_dense_plan_at_the_fps_ceiling() {
    let fps = Seconds::new(i64::MAX, crate::timeline::MAX_TIMELINE_SECONDS);
    let mut project = base_project();
    project.fps = Some(fps);
    project.timeline.tracks = vec![track(vec![clip_with(vec![crop(vec![
        key(0, 10.0, 10.0, 80.0, 80.0),
        key(1, 10.0, 10.0, 50.0, 80.0),
    ])])])];
    let frames = crate::report::frame_edge(&s(5), &fps);
    let report = crate::report::RenderReport {
        version: REPORT_VERSION,
        sequence: 1,
        revision: project.revision,
        output: "out.mp4".into(),
        fit: Fit::Stretch,
        canvas: None,
        fps,
        duration: s(5),
        frame_count: frames,
        windows: vec![RenderWindow {
            start_frame: 0,
            frames,
            encoder: None,
        }],
        frame_map: vec![crate::report::FrameSpan {
            start_frame: 0,
            frames,
            timeline_start: s(0),
            timeline_end: s(5),
            source: shot(1, 1),
            origin: None,
        }],
    };
    let expect = Expectation::CropStable {
        max_move_pct_per_sec: 25.0,
        hold_size: true,
    };
    let outcome = evaluate(&project, &report, &range(expect, 0, 5));
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("dense passes"));
}
