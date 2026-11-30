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

/// A keyed window's width/height are what `crop=pw:ph` actually renders, and
/// its fractional x/y only need the one source pixel ffmpeg's round/clamp can
/// move. 321x241 makes both effects visible: 50% rounds to an odd 161/121 and
/// the even quantizer renders 160/120, while 4.8% is under the 5% margin by
/// less than a pixel.
#[test]
fn work_in_frame_uses_the_rendered_even_window_and_one_pixel_slack() {
    let keyed = |x: f64| Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![key(0, x, 20.0, 50.0, 50.0)],
        origin: s(0),
    };
    let expect = range(Expectation::WorkInFrame { margin_pct: 5.0 }, 0, 5);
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

    // 4.8% of 321 is 15.408 px: 0.642 px inside the required 16.05 px.
    for (fit, canvas) in &fits {
        let project = sized_project((321, 241), (640, 480), vec![keyed(4.8)]);
        let mut report = report(&[(150, shot(1, 1))]);
        report.fit = *fit;
        report.canvas = canvas.clone();
        let outcome = evaluate(&project, &report, &expect);
        assert_eq!(outcome.result, CheckResult::Pass, "{fit:?}: {outcome:?}");
    }

    // 4.377% is 14.05 px, two pixels inside: the slack is one, so it fails.
    for (fit, canvas) in &fits {
        let project = sized_project((321, 241), (640, 480), vec![keyed(4.377)]);
        let mut report = report(&[(150, shot(1, 1))]);
        report.fit = *fit;
        report.canvas = canvas.clone();
        let outcome = evaluate(&project, &report, &expect);
        assert_eq!(outcome.result, CheckResult::Fail, "{fit:?}: {outcome:?}");
        assert!(outcome.detail.unwrap().contains("margin"), "{fit:?}");
    }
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
/// left/right 12.5% bands are gone. A box in the kept centre keeps its margin;
/// a box wholly in a hidden band has no picture left and fails; a box
/// straddling the cut is clipped to the canvas edge and fails the margin.
#[test]
fn work_in_frame_centre_crops_the_source_under_cover() {
    let effect = |keyed: bool, x: f64, y: f64, w: f64, h: f64| {
        if keyed {
            Effect::Crop {
                x: 0.0,
                y: 0.0,
                w: 100.0,
                h: 100.0,
                keys: vec![key(0, x, y, w, h)],
                origin: s(0),
            }
        } else {
            Effect::Crop {
                x,
                y,
                w,
                h,
                keys: Vec::new(),
                origin: s(0),
            }
        }
    };
    let expect = range(Expectation::WorkInFrame { margin_pct: 5.0 }, 0, 5);
    let mut report = report(&[(150, shot(1, 1))]);
    report.fit = Fit::Cover;
    report.canvas = Some(VideoSettings {
        width: 640,
        height: 480,
    });

    for keyed in [false, true] {
        // Source x 20..70 → canvas x 10..76.7, y 20..70 → 20..70: inside.
        let project = sized_project(
            (1280, 720),
            (640, 480),
            vec![effect(keyed, 20.0, 20.0, 50.0, 50.0)],
        );
        let outcome = evaluate(&project, &report, &expect);
        assert_eq!(
            outcome.result,
            CheckResult::Pass,
            "keyed {keyed}: {outcome:?}"
        );

        // Source x 0..10 (0..12.5%): wholly in the hidden left band.
        let project = sized_project(
            (1280, 720),
            (640, 480),
            vec![effect(keyed, 0.0, 20.0, 10.0, 50.0)],
        );
        let outcome = evaluate(&project, &report, &expect);
        assert_eq!(
            outcome.result,
            CheckResult::Fail,
            "keyed {keyed}: {outcome:?}"
        );
        let detail = outcome.detail.unwrap();
        assert!(detail.contains("no picture"), "keyed {keyed}: {detail}");

        // Source x 5..25 straddles the cut: the visible half starts at 0.
        let project = sized_project(
            (1280, 720),
            (640, 480),
            vec![effect(keyed, 5.0, 20.0, 20.0, 50.0)],
        );
        let outcome = evaluate(&project, &report, &expect);
        assert_eq!(
            outcome.result,
            CheckResult::Fail,
            "keyed {keyed}: {outcome:?}"
        );
        assert!(
            outcome.detail.unwrap().contains("margin"),
            "keyed {keyed}: a clipped box loses the margin"
        );
    }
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
    let probe = RawProbe {
        streams: vec![RawStream {
            index: 0,
            codec_type: Some("video".into()),
            width: Some(640),
            height: Some(480),
            r_frame_rate: Some("30/1".into()),
            ..Default::default()
        }],
        format: RawFormat {
            format_name: "mp4".into(),
            duration: Some("60".into()),
            ..Default::default()
        },
    };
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
    let probe = RawProbe {
        streams: vec![RawStream {
            index: 0,
            codec_type: Some("video".into()),
            width: Some(640),
            height: Some(480),
            r_frame_rate: Some("30/1".into()),
            ..Default::default()
        }],
        format: RawFormat {
            format_name: "mp4".into(),
            duration: Some("60".into()),
            ..Default::default()
        },
    };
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

/// A keyed crop is cropped on the source canvas like any other picture, so a
/// window near the left edge passes once contain pads it and fails when the
/// same window is stretched across the canvas.
#[test]
fn a_keyed_crop_projects_through_the_contain_pad() {
    let expect = range(Expectation::WorkInFrame { margin_pct: 5.0 }, 0, 5);
    let mut report = report(&[(150, shot(1, 1))]);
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
    let probe = RawProbe {
        streams: vec![RawStream {
            index: 0,
            codec_type: Some("video".into()),
            width: Some(640),
            height: Some(480),
            r_frame_rate: Some("30/1".into()),
            ..Default::default()
        }],
        format: RawFormat {
            format_name: "mp4".into(),
            duration: Some("60".into()),
            ..Default::default()
        },
    };
    let (asset, _) = project
        .add_asset("/media/4x3.mp4".into(), probe)
        .expect("asset");
    project.timeline.tracks = vec![track(vec![Segment::Clip(Clip {
        effects: vec![Effect::Crop {
            x: 0.0,
            y: 10.0,
            w: 50.0,
            h: 80.0,
            keys: vec![key(0, 0.0, 10.0, 50.0, 80.0)],
            origin: s(0),
        }],
        ..Clip::new(1, asset, s(0), s(10))
    })])];

    // 640x480 in 1280x720: contain scales to 960x720 and pads 160 px each
    // side, so the source's left edge lands at 12.5 % of the canvas. The
    // 10..90 % window keeps 5 % top/bottom; under stretch its left edge
    // lands at 0 and fails.
    report.fit = Fit::Contain;
    let outcome = evaluate(&project, &report, &expect);
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    report.fit = Fit::Stretch;
    let outcome = evaluate(&project, &report, &expect);
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));
}

#[test]
fn work_in_frame_without_a_canvas_is_unverifiable() {
    // The report is the render's own account; a hand-built v2 with a fit that
    // needs the canvas but no canvas must not fall back to the project's
    // (possibly edited) size. Both branches refuse for contain and cover.
    let expect = range(Expectation::WorkInFrame { margin_pct: 5.0 }, 0, 5);
    let mut report = report(&[(150, shot(1, 1))]);
    let static_crop = with_crop(crop(Vec::new()));
    let keyed = with_crop(crop(vec![key(0, 10.0, 10.0, 50.0, 50.0)]));

    for fit in [crate::Fit::Contain, crate::Fit::Cover] {
        report.fit = fit;
        let outcome = evaluate(&static_crop, &report, &expect);
        assert_eq!(
            outcome.result,
            CheckResult::Unverifiable,
            "{fit:?}: {outcome:?}"
        );
        assert!(
            outcome.detail.unwrap().contains("report carries no canvas"),
            "{fit:?}: the detail says to re-export"
        );

        let outcome = evaluate(&keyed, &report, &expect);
        assert_eq!(
            outcome.result,
            CheckResult::Unverifiable,
            "{fit:?}: {outcome:?}"
        );
        assert!(
            outcome.detail.unwrap().contains("report carries no canvas"),
            "{fit:?}: the keyed branch refuses too"
        );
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
    let zoomed = project_with(vec![track(vec![clip_with(vec![Effect::Scale {
        w: 200.0,
        h: 200.0,
    }])])]);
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
        Effect::Scale { w: 50.0, h: 50.0 },
    ])])]);
    let outcome = evaluate(&shrunk, &report, &expect(5.0));
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // A small offset on that inset picture still keeps every margin.
    let shifted = project_with(vec![track(vec![clip_with(vec![
        crop(Vec::new()),
        Effect::Scale { w: 50.0, h: 50.0 },
        Effect::Offset { x: 10.0, y: 0.0 },
    ])])]);
    let outcome = evaluate(&shifted, &report, &expect(5.0));
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // An offset that pushes the picture to the edge loses its margin.
    let pushed = project_with(vec![track(vec![clip_with(vec![Effect::Offset {
        x: 50.0,
        y: 0.0,
    }])])]);
    let outcome = evaluate(&pushed, &report, &expect(5.0));
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
}

#[test]
fn work_in_frame_refuses_a_keyed_crop_mixed_with_another_effect() {
    // The exporter's `effect_chain` refuses this mix, so the check cannot
    // pick one render path; it must agree with `subject-in-frame`, not
    // silently judge the keyed window alone.
    let project = project_with(vec![track(vec![clip_with(vec![
        crop(vec![key(0, 10.0, 10.0, 80.0, 80.0)]),
        Effect::Scale { w: 50.0, h: 50.0 },
    ])])]);
    let report = report(&[(150, shot(1, 1))]);
    let outcome = evaluate(
        &project,
        &report,
        &range(Expectation::WorkInFrame { margin_pct: 5.0 }, 0, 5),
    );
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("keyed crop"));
}

#[test]
fn work_in_frame_reads_the_key_at_zero_not_the_static_fallback() {
    // The static fields say 10,10,80,80, but the key at 0 opens the
    // window to the full frame for the first two seconds.
    let project = with_crop(Effect::Crop {
        x: 10.0,
        y: 10.0,
        w: 80.0,
        h: 80.0,
        keys: vec![
            key(0, 0.0, 0.0, 100.0, 100.0),
            key(2, 10.0, 10.0, 80.0, 80.0),
        ],
        origin: Seconds::from_integer(0),
    });
    let report = report(&[(150, shot(1, 1))]);
    let outcome = evaluate(
        &project,
        &report,
        &range(Expectation::WorkInFrame { margin_pct: 5.0 }, 0, 5),
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("x 0.0"));
}

#[test]
fn work_in_frame_clamps_a_full_width_head_ramp() {
    // Base w=100, next key w=10: the renderer has no travel (cap 0), so x
    // stays pinned at 0. The raw pass window at 0.5 s is x=45,w=100; an
    // unclamped margin check (0%) would reject it even though the render
    // is still the full frame.
    let project = with_crop(Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![key(1, 90.0, 0.0, 10.0, 100.0)],
        origin: Seconds::from_integer(0),
    });
    let report = report(&[(150, shot(1, 1))]);
    let outcome = evaluate(
        &project,
        &report,
        &expectation(
            Expectation::WorkInFrame { margin_pct: 0.0 },
            1,
            Seconds::new(1, 2),
            Seconds::new(1, 2),
        ),
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
}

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

#[test]
fn keyed_crop_checks_agree_with_the_shared_planner() {
    // One planner output drives both expectations: the head-to-key pass
    // widens to 100% (the 5% margin fails), while the held key window
    // sits inside it. If the checker recomputed the timeline, one of
    // these would disagree with the pass it samples.
    let effect = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![
            key(0, 0.0, 0.0, 100.0, 100.0),
            key(2, 10.0, 10.0, 70.0, 70.0),
        ],
        origin: Seconds::from_integer(0),
    };
    let passes = crop_passes(&effect, Seconds::from_integer(10));
    assert_eq!(passes.len(), 2, "key at 0, then the key at 2");
    let window_at = |at: i64| {
        passes
            .iter()
            .rev()
            .find(|pass| pass.start <= s(at))
            .expect("a pass covers every sampled time")
            .window_at(s(at))
    };
    let inside = |window: CropWindow| {
        window.x >= 5.0
            && window.y >= 5.0
            && window.x + window.w <= 95.0
            && window.y + window.h <= 95.0
    };
    let project = with_crop(effect);
    let report = report(&[(150, shot(1, 1))]);
    for at in [1, 3] {
        let window = window_at(at);
        let expected = if inside(window) {
            CheckResult::Pass
        } else {
            CheckResult::Fail
        };
        let outcome = evaluate(
            &project,
            &report,
            &point(Expectation::WorkInFrame { margin_pct: 5.0 }, at),
        );
        assert_eq!(
            outcome.result, expected,
            "at {at}s the planner window is {window:?}: {outcome:?}"
        );
    }
}

#[test]
fn keyed_crop_checks_interpolate_a_past_end_key_then_stop() {
    // Key 20 sits past the clip end: the final pass keeps its authored
    // 1→20 spacing and only renders to 10 s. At 5 s the window is
    // 70 × 4/19 ≈ 14.7, so a 25 % margin fails; sampling the endpoint
    // time instead (as a stretched pass did) would have passed.
    let effect = Effect::Crop {
        x: 0.0,
        y: 25.0,
        w: 20.0,
        h: 20.0,
        keys: vec![
            key(1, 0.0, 25.0, 20.0, 20.0),
            key(20, 70.0, 25.0, 20.0, 20.0),
        ],
        origin: Seconds::from_integer(0),
    };
    let pass = crop_passes(&effect, Seconds::from_integer(10))
        .into_iter()
        .last()
        .expect("a pass covers the sample");
    assert_eq!(pass.render_end, Seconds::from_integer(10));
    let rendered = pass.window_at(Seconds::from_integer(5));
    assert!(
        (rendered.x - 280.0 / 19.0).abs() < 1e-9,
        "the pass ramps over the authored key spacing: {rendered:?}"
    );

    let project = with_crop(effect);
    let report = report(&[(300, shot(1, 1))]);
    let tight = evaluate(
        &project,
        &report,
        &point(Expectation::WorkInFrame { margin_pct: 25.0 }, 5),
    );
    assert_eq!(tight.result, CheckResult::Fail, "{tight:?}");
    let loose = evaluate(
        &project,
        &report,
        &point(Expectation::WorkInFrame { margin_pct: 10.0 }, 5),
    );
    assert_eq!(loose.result, CheckResult::Pass, "{loose:?}");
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
