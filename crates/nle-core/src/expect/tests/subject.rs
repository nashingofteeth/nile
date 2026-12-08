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
    let (_dir, stores) = subject_stores(&product);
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
    let (_dir, stores) = subject_stores(&product);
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
    let (_dir, stores) = subject_stores(&product);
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
    let (_dir, stores) = subject_stores(&product);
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
    let (_dir, stores) = subject_stores(&product);
    let expect = range(subject(&product.hash(), "face", None, 5.0, 1.0), 0, 1);

    let plain = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let outcome = evaluate_with(&plain, &report, &expect, &stores);
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // Shrinking keeps the box's place inside the visible window.
    let shrunk = project_with(vec![track(vec![clip_with(vec![Effect::Scale {
        w: 50.0,
        h: 50.0,
    }])])]);
    let outcome = evaluate_with(&shrunk, &report, &expect, &stores);
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // A 200% centre zoom pushes that near-edge box outside the frame.
    let zoomed = project_with(vec![track(vec![clip_with(vec![Effect::Scale {
        w: 200.0,
        h: 200.0,
    }])])]);
    let outcome = evaluate_with(&zoomed, &report, &expect, &stores);
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));

    // Moving the picture right pushes a centred box into the right edge.
    let centred = subject_fixture(
        s(5),
        5,
        vec![detected(300_000, 300_000, 200_000, 200_000, 1000)],
    );
    let (_dir, stores) = subject_stores(&centred);
    let expect = range(subject(&centred.hash(), "face", None, 5.0, 1.0), 0, 1);
    let right = project_with(vec![track(vec![clip_with(vec![Effect::Offset {
        x: 50.0,
        y: 0.0,
    }])])]);
    let outcome = evaluate_with(&right, &report, &expect, &stores);
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));

    // A smaller offset keeps it inside.
    let nudged = project_with(vec![track(vec![clip_with(vec![Effect::Offset {
        x: 20.0,
        y: 0.0,
    }])])]);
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
    let (_dir, stores) = subject_stores(&product);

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
fn subject_in_frame_judges_the_rendered_even_window() {
    // 321 px wide, a 50.3% window rounds down to 160 even pixels, not the
    // authored 161.46. A box ending at 152 px is exactly the rendered 5%
    // margin: with the half-pixel reserve it fails, while the authored width
    // (plus the same reserve) would call it inside.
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

    // 147..152 px.
    let tight = subject_product(
        Path::new("/media/sized.mp4"),
        s(0),
        s(5),
        0,
        frames(457_943),
    );
    let (_dir, stores) = subject_stores(&tight);
    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&tight.hash(), "face", None, 5.0, 1.0), 0, 1),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));

    // 145..150 px, two pixels further in, passes.
    let inside = subject_product(
        Path::new("/media/sized.mp4"),
        s(0),
        s(5),
        0,
        frames(451_713),
    );
    let (_dir, stores) = subject_stores(&inside);
    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&inside.hash(), "face", None, 5.0, 1.0), 0, 1),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // 151.5 px is exactly half a pixel inside the rendered margin: the reserve
    // is inclusive, so it still passes (a full-pixel reserve would fail it).
    let half = subject_product(
        Path::new("/media/sized.mp4"),
        s(0),
        s(5),
        0,
        frames(456_386),
    );
    let (_dir, stores) = subject_stores(&half);
    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&half.hash(), "face", None, 5.0, 1.0), 0, 1),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // FFmpeg rounds and chroma-aligns the window start: 60.28% of 321 is
    // 193.4988 -> 193 (odd) -> 192 even. The right edge is 316 px, so a box
    // ending at 310 px is 0.2 px outside the 6.2 px margin and must fail.
    let crop = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 39.0,
        h: 50.0,
        keys: vec![key(0, 60.28, 0.0, 39.0, 50.0)],
        origin: Seconds::from_integer(0),
    };
    let project = sized_project((321, 241), (321, 241), vec![crop]);
    let aligned = subject_product(
        Path::new("/media/sized.mp4"),
        s(0),
        s(5),
        0,
        (0..5)
            .map(|index| {
                frame_boxes(
                    index,
                    vec![detected(950_156, 100_000, 15_576, 100_000, 1000)],
                )
            })
            .collect(),
    );
    let (_dir, stores) = subject_stores(&aligned);
    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&aligned.hash(), "face", None, 5.0, 1.0), 0, 1),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));

    // 60.4% of 321 is 193.884: ffmpeg rounds to 194 (then even 194), so the
    // window starts 2 px later than a truncating helper would claim. The left
    // edge is 194, the 5% margin 200.2, and a box starting at 199 is 1.2 px
    // outside it.
    let crop = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 39.0,
        h: 50.0,
        keys: vec![key(0, 60.4, 0.0, 39.0, 50.0)],
        origin: Seconds::from_integer(0),
    };
    let project = sized_project((321, 241), (321, 241), vec![crop]);
    let rounded = subject_product(
        Path::new("/media/sized.mp4"),
        s(0),
        s(5),
        0,
        (0..5)
            .map(|index| {
                frame_boxes(
                    index,
                    vec![detected(619_938, 100_000, 15_576, 100_000, 1000)],
                )
            })
            .collect(),
    );
    let (_dir, stores) = subject_stores(&rounded);
    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&rounded.hash(), "face", None, 5.0, 1.0), 0, 1),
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
    let probe = RawProbe {
        streams: vec![RawStream {
            index: 0,
            codec_type: Some("audio".into()),
            ..Default::default()
        }],
        format: RawFormat {
            format_name: "mp4".into(),
            duration: Some("10".into()),
            ..Default::default()
        },
    };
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
    let (_dir, stores) = subject_stores(&product);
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
    let (_dir, stores) = subject_stores(&empty);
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
    let (_dir, stores) = subject_stores(&product);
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
fn subject_in_frame_is_unverifiable_on_a_cover_fit() {
    let mut report = report_at(s(5), &[(5, shot(1, 1))]);
    let product = subject_fixture(
        s(5),
        5,
        vec![detected(300_000, 300_000, 200_000, 200_000, 1000)],
    );
    let (_dir, stores) = subject_stores(&product);
    let expect = range(subject(&product.hash(), "face", None, 5.0, 1.0), 0, 1);
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);

    // `cover` crops the source after this check reads it; the same box that
    // passes under stretch cannot be judged from the source alone.
    report.fit = Fit::Stretch;
    let outcome = evaluate_with(&project, &report, &expect, &stores);
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // A canvas does not make `cover` verifiable for this check: the rule is
    // window-relative and a detection outside the delivered canvas is a
    // different question from the source-box mapping `work-in-frame` models.
    report.fit = Fit::Cover;
    report.canvas = Some(VideoSettings {
        width: 1920,
        height: 1080,
    });
    let outcome = evaluate_with(&project, &report, &expect, &stores);
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("cover"));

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
    let (_dir, stores) = subject_stores(&product);
    let expect = range(subject(&product.hash(), "face", None, 5.0, 1.0), 0, 1);

    let blend = report_at(s(5), &[(5, blend(7, Some(1), Some(2)))]);
    let outcome = evaluate_with(&project, &blend, &expect, &stores);
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("blend"));

    let mixed = project_with(vec![track(vec![clip_with(vec![
        crop(vec![key(0, 10.0, 10.0, 80.0, 80.0)]),
        Effect::Scale { w: 50.0, h: 50.0 },
    ])])]);
    let report = report_at(s(5), &[(5, shot(1, 1))]);
    let outcome = evaluate_with(&mixed, &report, &expect, &stores);
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("keyed crop"));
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
    let (_dir, stores) = subject_stores(&short);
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
    let (_dir, stores) = subject_stores(&incompatible);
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
    let (_dir, stores) = subject_stores(&product);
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
    let (_dir, stores) = subject_stores(&floored);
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
    let (_dir, stores) = subject_stores(&product);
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
    let (_dir, stores) = subject_stores(&product);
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
