use super::*;
use crate::time::Seconds;

#[test]
fn subject_in_frame_passes_a_box_that_keeps_the_margin() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let report = report_at(s(5), &[(5, shot(1, 1))]);
    let product = subject_fixture(
        s(5),
        5,
        vec![detected(300_000, 300_000, 200_000, 200_000, 1000)],
    );
    let stores = subject_stores(&product);
    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&product.hash(), "face", None, 5.0, 1.0), 0, 1),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
    assert_eq!(outcome.check, "subject_in_frame");
    assert!(outcome.detail.unwrap().contains("5/5"));
}

#[test]
fn subject_in_frame_fails_a_box_outside_the_margin() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let report = report_at(s(5), &[(5, shot(1, 1))]);
    let product = subject_fixture(s(5), 5, vec![detected(0, 300_000, 200_000, 200_000, 1000)]);
    let stores = subject_stores(&product);
    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&product.hash(), "face", None, 5.0, 1.0), 0, 1),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));
}

#[test]
fn subject_in_frame_checks_the_box_against_the_crop_window() {
    let product = subject_fixture(
        s(5),
        5,
        vec![detected(600_000, 300_000, 100_000, 200_000, 1000)],
    );
    let stores = subject_stores(&product);
    let project = project_with(vec![track(vec![clip_with(vec![Effect::Crop {
        x: 50.0,
        y: 0.0,
        w: 50.0,
        h: 100.0,
        keys: Vec::new(),
        origin: Seconds::from_integer(0),
    }])])]);
    let report = report_at(s(5), &[(5, shot(1, 1))]);
    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&product.hash(), "face", None, 5.0, 1.0), 0, 1),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // A box left of the crop window is outside the visible picture.
    let product = subject_fixture(
        s(5),
        5,
        vec![detected(100_000, 300_000, 100_000, 200_000, 1000)],
    );
    let stores = subject_stores(&product);
    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&product.hash(), "face", None, 5.0, 1.0), 0, 1),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
}

#[test]
fn subject_in_frame_composes_static_scale_and_offset() {
    let report = report_at(s(5), &[(5, shot(1, 1))]);
    // A box at 10..20% keeps the 5% margin at 1x.
    let product = subject_fixture(
        s(5),
        5,
        vec![detected(100_000, 100_000, 100_000, 100_000, 1000)],
    );
    let stores = subject_stores(&product);
    let expect = range(subject(&product.hash(), "face", None, 5.0, 1.0), 0, 1);

    let plain = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let outcome = evaluate_with(&plain, &report, &expect, &stores);
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // Shrinking keeps the box's place inside the visible window.
    let shrunk = project_with(vec![track(vec![clip_with(vec![Effect::scale(
        50.0, 50.0,
    )])])]);
    let outcome = evaluate_with(&shrunk, &report, &expect, &stores);
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // A 200% centre zoom pushes that near-edge box outside the frame.
    let zoomed = project_with(vec![track(vec![clip_with(vec![Effect::scale(
        200.0, 200.0,
    )])])]);
    let outcome = evaluate_with(&zoomed, &report, &expect, &stores);
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));

    // Moving the picture right pushes a centred box into the right edge.
    let centred = subject_fixture(
        s(5),
        5,
        vec![detected(300_000, 300_000, 200_000, 200_000, 1000)],
    );
    let stores = subject_stores(&centred);
    let expect = range(subject(&centred.hash(), "face", None, 5.0, 1.0), 0, 1);
    let right = project_with(vec![track(vec![clip_with(vec![Effect::offset(
        50.0, 0.0,
    )])])]);
    let outcome = evaluate_with(&right, &report, &expect, &stores);
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));

    // A smaller offset keeps it inside.
    let nudged = project_with(vec![track(vec![clip_with(vec![Effect::offset(
        20.0, 0.0,
    )])])]);
    let outcome = evaluate_with(&nudged, &report, &expect, &stores);
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
}

#[test]
fn subject_in_frame_checks_a_keyed_crop_at_each_key() {
    let report = report_at(s(30), &[(300, shot(1, 1))]);
    let product = subject_fixture(
        s(30),
        300,
        vec![detected(300_000, 300_000, 200_000, 200_000, 1000)],
    );
    let stores = subject_stores(&product);

    // From 0 to 5 s the keyed crop ramps from the full frame to the right
    // half; the centred box stays visible early, then is cut away.
    let project = project_with(vec![track(vec![clip_with(vec![crop(vec![
        key(0, 0.0, 0.0, 100.0, 100.0),
        key(5, 50.0, 0.0, 50.0, 100.0),
    ])])])]);
    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&product.hash(), "face", None, 5.0, 1.0), 0, 1),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&product.hash(), "face", None, 5.0, 1.0), 5, 6),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));
}

#[test]
fn subject_in_frame_judges_the_canvas_space_crop_window() {
    // A crop is a canvas-space window rounded by the export's own 2x keyed
    // pass tracker: 50.3% of the 2x 642-px canvas rounds to 323 (161.5 source
    // px), not 1x's 161. A box ending at 153 px keeps the 5% margin (94.74%),
    // while one ending at 154 px does not (95.36%).
    let frames = |x: u32| {
        (0..5)
            .map(|index| frame_boxes(index, vec![detected(x, 100_000, 15_576, 100_000, 1000)]))
            .collect()
    };
    let crop = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 50.3,
        h: 50.0,
        keys: vec![key(0, 0.0, 0.0, 50.3, 50.0)],
        origin: Seconds::from_integer(0),
    };
    let project = sized_project((321, 241), (321, 241), vec![crop]);
    let report = report_at(s(5), &[(5, shot(1, 1))]);

    // 147..152 px: inside the 5% margin of the 161.5 px window.
    let inside = subject_product(
        Path::new("/media/sized.mp4"),
        s(0),
        s(5),
        0,
        frames(457_943),
    );
    let stores = subject_stores(&inside);
    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&inside.hash(), "face", None, 5.0, 1.0), 0, 1),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // 149..154 px: just outside the 5% margin.
    let outside = subject_product(
        Path::new("/media/sized.mp4"),
        s(0),
        s(5),
        0,
        frames(464_174),
    );
    let stores = subject_stores(&outside);
    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&outside.hash(), "face", None, 5.0, 1.0), 0, 1),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));
}

#[test]
fn subject_in_frame_is_unverifiable_without_a_frame_size() {
    // A keyed crop must size its window from the asset probe; an audio-only
    // asset has no frame size, so the check answers "unverifiable" rather than
    // guessing from the authored percentage.
    let mut project = Project::new();
    project.fps = Some(Seconds::from_integer(30));
    project.video = Some(VideoSettings {
        width: 1920,
        height: 1080,
    });
    let probe = crate::testing::Probe::new()
        .duration("10")
        .audio_only()
        .build();
    let (asset, _) = project
        .add_asset("/media/audio-only.mp4".into(), probe)
        .expect("asset");
    project.timeline.tracks = vec![track(vec![Segment::Clip(Clip {
        effects: vec![crop(vec![key(0, 0.0, 0.0, 50.0, 50.0)])],
        ..Clip::new(1, asset, s(0), s(10))
    })])];
    let product = subject_product(
        Path::new("/media/audio-only.mp4"),
        s(0),
        s(5),
        0,
        (0..5)
            .map(|index| {
                frame_boxes(
                    index,
                    vec![detected(300_000, 300_000, 200_000, 200_000, 1000)],
                )
            })
            .collect(),
    );
    let stores = subject_stores(&product);
    let outcome = evaluate_with(
        &project,
        &report_at(s(5), &[(5, shot(1, 1))]),
        &range(subject(&product.hash(), "face", None, 5.0, 1.0), 0, 1),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    assert!(
        outcome.detail.unwrap().contains("frame size"),
        "the detail names the missing probe"
    );
}

#[test]
fn subject_in_frame_fails_when_the_subject_is_absent_or_the_frame_is_wrong() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let report = report_at(s(5), &[(5, shot(1, 1))]);
    let empty = subject_fixture(s(5), 5, Vec::new());
    let stores = subject_stores(&empty);
    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&empty.hash(), "face", None, 5.0, 1.0), 0, 1),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("no face"));

    // A different asset on screen is a failure, not an unverifiable pass.
    let product = subject_fixture(
        s(5),
        5,
        vec![detected(300_000, 300_000, 200_000, 200_000, 1000)],
    );
    let stores = subject_stores(&product);
    let other = report_at(s(5), &[(5, shot(1, 2))]);
    let outcome = evaluate_with(
        &project,
        &other,
        &range(subject(&product.hash(), "face", None, 5.0, 1.0), 0, 1),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("asset #2"));

    let black = report_at(s(5), &[(5, FrameSource::Black)]);
    let outcome = evaluate_with(
        &project,
        &black,
        &range(subject(&product.hash(), "face", None, 5.0, 1.0), 0, 1),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("black"));
}

#[test]
fn subject_in_frame_models_cover_fit() {
    let mut report = report_at(s(5), &[(5, shot(1, 1))]);
    let product = subject_fixture(
        s(5),
        5,
        vec![detected(400_000, 300_000, 200_000, 200_000, 1000)],
    );
    let stores = subject_stores(&product);
    let expect = range(subject(&product.hash(), "face", None, 5.0, 1.0), 0, 1);
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);

    report.fit = Fit::Stretch;
    let outcome = evaluate_with(&project, &report, &expect, &stores);
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // A 16:9 source on a 9:16 cover canvas keeps the centre 31.64% band:
    // the centred box stays inside the margin.
    report.fit = Fit::Cover;
    report.canvas = Some(VideoSettings {
        width: 1080,
        height: 1920,
    });
    let outcome = evaluate_with(&project, &report, &expect, &stores);
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // A box at source x 30..50% straddles the hidden left band; it is not
    // visible in the cover output and fails the margin.
    let edge = subject_fixture(
        s(5),
        5,
        vec![detected(300_000, 300_000, 200_000, 200_000, 1000)],
    );
    let edge_stores = subject_stores(&edge);
    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&edge.hash(), "face", None, 5.0, 1.0), 0, 1),
        &edge_stores,
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));

    // Cover needs the report's output canvas; without it, re-export.
    report.canvas = None;
    let outcome = evaluate_with(&project, &report, &expect, &stores);
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("canvas"));

    // `contain` shows the whole source, just letterboxed, so it still answers.
    report.fit = Fit::Contain;
    let outcome = evaluate_with(&project, &report, &expect, &stores);
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
}

#[test]
fn subject_in_frame_is_unverifiable_without_a_single_source_picture() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let product = subject_fixture(
        s(5),
        5,
        vec![detected(300_000, 300_000, 200_000, 200_000, 1000)],
    );
    let stores = subject_stores(&product);
    let expect = range(subject(&product.hash(), "face", None, 5.0, 1.0), 0, 1);

    let blend = report_at(s(5), &[(5, blend(7, Some(1), Some(2)))]);
    let outcome = evaluate_with(&project, &blend, &expect, &stores);
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("blend"));
}

#[test]
fn subject_in_frame_checks_a_keyed_crop_with_a_keyed_colour_effect() {
    // A keyed crop beside a keyed eq resolves both at every sampled frame:
    // eq leaves the geometry alone, while the crop pans from the full frame to
    // the right half over two seconds, cutting the centred box out late.
    let report = report_at(s(30), &[(90, shot(1, 1))]);
    let product = subject_fixture(
        s(30),
        90,
        vec![detected(300_000, 300_000, 200_000, 200_000, 1000)],
    );
    let stores = subject_stores(&product);
    let eq = Effect::Eq {
        brightness: 0.0,
        contrast: 1.0,
        saturation: 1.0,
        keys: vec![EqKey::new(
            s(1),
            Ease::Linear,
            EqParams {
                brightness: 0.2,
                contrast: 1.2,
                saturation: 0.8,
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
            key(0, 0.0, 0.0, 100.0, 100.0),
            key(2, 50.0, 0.0, 50.0, 100.0),
        ]),
        eq,
    ])])]);
    let outcome = evaluate_with(
        &project,
        &report,
        &point(subject(&product.hash(), "face", None, 5.0, 1.0), 0),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&product.hash(), "face", None, 5.0, 1.0), 2, 3),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));
}

#[test]
fn subject_in_frame_resolves_keyed_scale_geometry() {
    // The geometry tracker resolves the keyed scale at each sampled frame:
    // before the key the box keeps its margin, after the 200% centre zoom
    // pushes it past the left edge.
    let report = report_at(s(30), &[(300, shot(1, 1))]);
    let product = subject_fixture(
        s(30),
        300,
        vec![detected(60_000, 300_000, 200_000, 200_000, 1000)],
    );
    let stores = subject_stores(&product);
    let project = project_with(vec![track(vec![clip_with(vec![Effect::Scale {
        w: 100.0,
        h: 100.0,
        keys: vec![ScaleKey::new(
            s(2),
            Ease::Linear,
            ScaleParams { w: 200.0, h: 200.0 },
        )],
        origin: s(0),
    }])])]);
    let outcome = evaluate_with(
        &project,
        &report,
        &point(subject(&product.hash(), "face", None, 5.0, 1.0), 0),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&product.hash(), "face", None, 5.0, 1.0), 2, 3),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));
}

#[test]
fn subject_in_frame_accepts_a_cover_reframe_stack() {
    // The clip expert's portrait placement: crop the left 9:16 window on a
    // 4:3 source canvas, centre it with Offset, and scale it to the cover
    // viewport with headroom. The subject stays inside the delivered frame.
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
    let report = report_at_fit(
        Fit::Cover,
        Some(VideoSettings {
            width: 1080,
            height: 1920,
        }),
        s(5),
        &[(5, shot(1, 1))],
    );
    let product = subject_product(
        std::path::Path::new("/media/sized.mp4"),
        s(0),
        s(5),
        0,
        (0..5)
            .map(|index| {
                frame_boxes(
                    index,
                    vec![detected(100_000, 400_000, 200_000, 200_000, 1000)],
                )
            })
            .collect(),
    );
    let stores = subject_stores(&product);
    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&product.hash(), "face", None, 5.0, 1.0), 0, 1),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    let hidden = subject_product(
        std::path::Path::new("/media/sized.mp4"),
        s(0),
        s(5),
        0,
        (0..5)
            .map(|index| {
                frame_boxes(
                    index,
                    vec![detected(800_000, 400_000, 150_000, 200_000, 1000)],
                )
            })
            .collect(),
    );
    let stores = subject_stores(&hidden);
    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&hidden.hash(), "face", None, 5.0, 1.0), 0, 1),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));
}

#[test]
fn subject_in_frame_reports_missing_grid_coverage_and_bad_products() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let report = report_at(s(5), &[(5, shot(1, 1))]);
    let short = subject_fixture(
        s(5),
        2,
        vec![detected(300_000, 300_000, 200_000, 200_000, 1000)],
    );
    let stores = subject_stores(&short);
    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&short.hash(), "face", None, 5.0, 1.0), 0, 1),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("outside the product grid"));

    let mut incompatible = subject_fixture(
        s(5),
        5,
        vec![detected(300_000, 300_000, 200_000, 200_000, 1000)],
    );
    incompatible.sample.version = SAMPLE_VERSION + 1;
    let stores = subject_stores(&incompatible);
    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&incompatible.hash(), "face", None, 5.0, 1.0), 0, 1),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("incompatible"));

    let missing = subject("a1-0000000000000000", "face", None, 5.0, 1.0);
    let outcome = evaluate_with(&project, &report, &range(missing, 0, 1), &stores);
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
}

#[test]
fn subject_in_frame_filters_label_instance_and_confidence() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let report = report_at(s(5), &[(5, shot(1, 1))]);
    let boxes = vec![
        DetectedBox {
            subject: SubjectKey {
                label: "face".to_string(),
                id: Some("spk-2".to_string()),
            },
            rect: BoxRect {
                x: 300_000,
                y: 300_000,
                w: 200_000,
                h: 200_000,
            },
            confidence_milli: 400,
        },
        DetectedBox {
            subject: SubjectKey {
                label: "face".to_string(),
                id: Some("spk-3".to_string()),
            },
            rect: BoxRect {
                x: 0,
                y: 0,
                w: 100_000,
                h: 100_000,
            },
            confidence_milli: 1000,
        },
    ];
    let product = subject_fixture(s(5), 5, boxes);
    let stores = subject_stores(&product);
    let expect = subject(&product.hash(), "face", None, 5.0, 1.0);
    let outcome = evaluate_with(&project, &report, &range(expect, 0, 1), &stores);
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");

    // Narrow to the inside box by id; the low-confidence outside box is
    // ignored by the threshold.
    let inside = subject(&product.hash(), "face", Some("spk-2"), 5.0, 0.3);
    let outcome = evaluate_with(&project, &report, &range(inside, 0, 1), &stores);
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // A product that retained less than the asked-for threshold cannot
    // answer "no face" — it is unverifiable.
    let mut floored = subject_fixture(
        s(5),
        5,
        vec![detected(300_000, 300_000, 200_000, 200_000, 940)],
    );
    if let ProductResult::SubjectBoxes { floor_milli, .. } = &mut floored.result {
        *floor_milli = 900;
    }
    let stores = subject_stores(&floored);
    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&floored.hash(), "face", None, 5.0, 0.5), 0, 1),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
}

#[test]
fn subject_in_frame_names_boxes_below_the_threshold() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let report = report_at(s(5), &[(5, shot(1, 1))]);
    let product = subject_fixture(
        s(5),
        5,
        vec![detected(300_000, 300_000, 200_000, 200_000, 400)],
    );
    let stores = subject_stores(&product);
    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&product.hash(), "face", None, 5.0, 0.5), 0, 1),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    let detail = outcome.detail.unwrap();
    assert!(detail.contains("min_confidence 0.50"), "{detail}");
    assert!(detail.contains("highest box is 0.40"), "{detail}");
}

#[test]
fn subject_in_frame_is_unverifiable_when_the_source_moved() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("a.mp4");
    std::fs::write(&source, b"first").unwrap();
    let meta = std::fs::metadata(&source).unwrap();
    let (secs, nanos) = meta
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| (d.as_secs(), d.subsec_nanos()))
        .unwrap();
    let mut product = subject_fixture(
        s(5),
        5,
        vec![detected(300_000, 300_000, 200_000, 200_000, 1000)],
    );
    product.sample.source = SourceSignature {
        source: source.display().to_string(),
        source_arg: source.display().to_string(),
        source_size: meta.len(),
        source_mtime_secs: secs,
        source_mtime_nanos: nanos,
    };
    let stores = subject_stores(&product);
    let mut project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    project.media[0].path = source.clone();
    let report = report_at(s(5), &[(5, shot(1, 1))]);
    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&product.hash(), "face", None, 5.0, 1.0), 0, 1),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    let file = std::fs::File::options().write(true).open(&source).unwrap();
    file.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5))
        .unwrap();
    drop(file);
    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&product.hash(), "face", None, 5.0, 1.0), 0, 1),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("source changed"));
}

#[test]
fn subject_in_frame_accounts_for_adjustment_geometry() {
    let mut report = report_at(s(5), &[(5, shot(1, 1))]);
    report.canvas = Some(VideoSettings {
        width: 1920,
        height: 1080,
    });
    let product = subject_fixture(
        s(5),
        5,
        vec![detected(300_000, 300_000, 200_000, 200_000, 1000)],
    );
    let stores = subject_stores(&product);
    let expect = range(subject(&product.hash(), "face", None, 5.0, 1.0), 0, 1);
    let run = |effects: Vec<Effect>| {
        let adjustment = Segment::Adjustment(crate::timeline::AdjustmentSegment {
            id: 50,
            duration: s(10),
            effects,
        });
        let project = project_with(vec![track(vec![clip(1, 1, 10)]), track(vec![adjustment])]);
        evaluate_with(&project, &report, &expect, &stores)
    };
    // An inset adjustment crop keeps the centred box inside the visible window.
    let outcome = run(vec![Effect::crop(10.0, 10.0, 80.0, 80.0)]);
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
    // The right-half adjustment crop cuts the visible window at 50%, pushing
    // the 30..50% box onto the edge of the delivered picture.
    let outcome = run(vec![Effect::crop(0.0, 0.0, 50.0, 100.0)]);
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));
}

#[test]
fn subject_in_frame_tracks_adjustment_geometry_on_the_canvas() {
    let mut report = report_at(s(5), &[(5, shot(1, 1))]);
    report.canvas = Some(VideoSettings {
        width: 1920,
        height: 1080,
    });
    let clip_crop = |x: f64, y: f64, w: f64, h: f64| Effect::Crop {
        x,
        y,
        w,
        h,
        keys: Vec::new(),
        origin: s(0),
    };
    let run =
        |clip_effects: Vec<Effect>, adjustment_effects: Vec<Effect>, boxes: Vec<DetectedBox>| {
            let product = subject_fixture(s(5), 5, boxes);
            let stores = subject_stores(&product);
            let adjustment = Segment::Adjustment(crate::timeline::AdjustmentSegment {
                id: 50,
                duration: s(10),
                effects: adjustment_effects,
            });
            let project = project_with(vec![
                track(vec![clip_with(clip_effects)]),
                track(vec![adjustment]),
            ]);
            let expect = range(subject(&product.hash(), "face", None, 5.0, 1.0), 0, 1);
            evaluate_with(&project, &report, &expect, &stores)
        };
    let box_at = |x: u32, y: u32, w: u32, h: u32| detected(x, y, w, h, 1000);

    // The clip occupies canvas x 1152..1920; the adjustment's full-canvas
    // crop keeps x 0..960, so no delivered picture remains.
    let outcome = run(
        vec![clip_crop(60.0, 20.0, 40.0, 60.0)],
        vec![Effect::crop(0.0, 0.0, 50.0, 100.0)],
        vec![box_at(400_000, 400_000, 200_000, 200_000)],
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("no picture"));

    // The full-canvas offset moves the clip content to canvas x 0..672; a box
    // at source 25..45% lands at 0..384 and touches the delivered left edge.
    // Applying the offset relative to the clip box would keep a margin.
    let outcome = run(
        vec![clip_crop(20.0, 20.0, 40.0, 60.0)],
        vec![Effect::offset(-25.0, 0.0)],
        vec![box_at(250_000, 400_000, 200_000, 200_000)],
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));

    // The full-canvas matte ellipse covers source 0..50% both axes; the clip
    // content and box stay inside its inset corner. Applying the matte to the
    // clip box would shrink it around the box's edge and wrongly fail.
    let outcome = run(
        vec![clip_crop(20.0, 20.0, 40.0, 60.0)],
        vec![Effect::matte(0.0, 0.0, 50.0, 50.0, 0.0)],
        vec![box_at(300_000, 300_000, 100_000, 100_000)],
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
}
