use super::*;

fn subject_product() -> AnalysisProduct {
    AnalysisProduct {
        version: PRODUCT_VERSION,
        analyzer: AnalyzerInfo {
            name: "test-detector".to_string(),
            version: 1,
        },
        sample: ProductSample {
            version: SAMPLE_VERSION,
            key: "0123456789abcdef".to_string(),
            params: "fedcba9876543210".to_string(),
            source: SourceSignature {
                source: "/media/a.mp4".to_string(),
                source_arg: "/media/a.mp4".to_string(),
                source_size: 1,
                source_mtime_secs: 2,
                source_mtime_nanos: 3,
            },
        },
        result: ProductResult::SubjectBoxes {
            grid: SampleGrid {
                start: s(0),
                fps: s(30),
                width: 64,
                height: 36,
            },
            labels: vec!["face".to_string()],
            floor_milli: 0,
            frames: vec![FrameBoxes {
                index: 0,
                boxes: vec![DetectedBox {
                    subject: SubjectKey {
                        label: "face".to_string(),
                        id: Some("spk-2".to_string()),
                    },
                    rect: BoxRect {
                        x: 312_500,
                        y: 333_333,
                        w: 125_000,
                        h: 166_667,
                    },
                    confidence_milli: 940,
                }],
            }],
        },
    }
}

#[test]
fn subject_boxes_validate_their_grid_order_and_bounds() {
    let product = subject_product();
    product.validate().expect("the fixture is valid");
    assert!(product.is_compatible(SAMPLE_VERSION));
    assert!(!product.is_compatible(SAMPLE_VERSION - 1));

    let invalid = |mutate: &dyn Fn(&mut AnalysisProduct), what: &str| {
        let mut product = subject_product();
        mutate(&mut product);
        assert!(product.validate().is_err(), "{what}");
    };
    invalid(
        &|product| {
            let ProductResult::SubjectBoxes { grid, .. } = &mut product.result else {
                panic!("subject fixture")
            };
            grid.fps = s(0);
        },
        "zero fps",
    );
    invalid(
        &|product| {
            let ProductResult::SubjectBoxes { labels, .. } = &mut product.result else {
                panic!("subject fixture")
            };
            labels.clear();
        },
        "no labels",
    );
    invalid(
        &|product| {
            let ProductResult::SubjectBoxes { labels, .. } = &mut product.result else {
                panic!("subject fixture")
            };
            labels.insert(0, "zebra".to_string());
        },
        "labels not sorted",
    );
    invalid(
        &|product| {
            let ProductResult::SubjectBoxes { frames, .. } = &mut product.result else {
                panic!("subject fixture")
            };
            frames[0].index = 2;
        },
        "frame index mismatch",
    );
    invalid(
        &|product| {
            let ProductResult::SubjectBoxes { frames, .. } = &mut product.result else {
                panic!("subject fixture")
            };
            frames[0].boxes[0].rect.w = 0;
        },
        "zero-side box",
    );
    invalid(
        &|product| {
            let ProductResult::SubjectBoxes { frames, .. } = &mut product.result else {
                panic!("subject fixture")
            };
            frames[0].boxes[0].rect.x = 900_000;
            frames[0].boxes[0].rect.w = 200_000;
        },
        "box leaves the picture",
    );
    invalid(
        &|product| {
            let ProductResult::SubjectBoxes { frames, .. } = &mut product.result else {
                panic!("subject fixture")
            };
            frames[0].boxes[0].confidence_milli = 1001;
        },
        "confidence above 1000",
    );
    invalid(
        &|product| {
            let ProductResult::SubjectBoxes { grid, .. } = &mut product.result else {
                panic!("subject fixture")
            };
            grid.start = s(-1);
        },
        "negative grid start",
    );
    invalid(
        &|product| {
            let ProductResult::SubjectBoxes { grid, .. } = &mut product.result else {
                panic!("subject fixture")
            };
            grid.width = 0;
        },
        "zero grid width",
    );
    invalid(
        &|product| {
            let ProductResult::SubjectBoxes { labels, .. } = &mut product.result else {
                panic!("subject fixture")
            };
            labels.push("face".to_string());
        },
        "duplicate labels",
    );
    invalid(
        &|product| {
            let ProductResult::SubjectBoxes { floor_milli, .. } = &mut product.result else {
                panic!("subject fixture")
            };
            *floor_milli = 1001;
        },
        "floor above 1000",
    );
    invalid(
        &|product| {
            let ProductResult::SubjectBoxes { frames, .. } = &mut product.result else {
                panic!("subject fixture")
            };
            frames[0].boxes[0].subject.label = "person".to_string();
        },
        "undeclared subject label",
    );
    invalid(
        &|product| {
            let ProductResult::SubjectBoxes { frames, .. } = &mut product.result else {
                panic!("subject fixture")
            };
            frames[0].boxes[0].subject.id = Some(String::new());
        },
        "empty subject id",
    );
    invalid(
        &|product| {
            let ProductResult::SubjectBoxes {
                frames,
                floor_milli,
                ..
            } = &mut product.result
            else {
                panic!("subject fixture")
            };
            *floor_milli = 1000;
            frames[0].boxes[0].confidence_milli = 999;
        },
        "confidence below floor",
    );
    invalid(
        &|product| {
            let ProductResult::SubjectBoxes { frames, .. } = &mut product.result else {
                panic!("subject fixture")
            };
            frames[0].boxes.push(DetectedBox {
                subject: SubjectKey {
                    label: "face".to_string(),
                    id: None,
                },
                rect: BoxRect {
                    x: 0,
                    y: 0,
                    w: 1,
                    h: 1,
                },
                confidence_milli: 1000,
            });
        },
        "boxes not in canonical order",
    );
}

#[test]
fn the_sample_grid_index_is_an_exact_rational_floor() {
    let grid = SampleGrid {
        start: s(0),
        fps: Seconds::new(30_000, 1001),
        width: 64,
        height: 36,
    };
    assert_eq!(grid.index_at(s(0)), Some(0));
    let frame_one = Seconds::new(1001, 30_000);
    assert_eq!(grid.index_at(frame_one), Some(1));
    // Just after the boundary is the next frame; just before it is not.
    let before = frame_one - Seconds::new(1, 1_000_000);
    assert_eq!(grid.index_at(before), Some(0));
    let after = frame_one + Seconds::new(1, 1_000_000);
    assert_eq!(grid.index_at(after), Some(1));
    assert_eq!(grid.index_at(-Seconds::from_integer(1)), None);
    let late = SampleGrid {
        start: s(10),
        ..grid
    };
    assert_eq!(late.index_at(s(9)), None);
    assert_eq!(late.index_at(s(10)), Some(0));
}

#[test]
fn sorting_detected_boxes_matches_the_validation_order() {
    let mut boxes = vec![
        DetectedBox {
            subject: SubjectKey {
                label: "person".to_string(),
                id: None,
            },
            rect: BoxRect {
                x: 0,
                y: 0,
                w: 10,
                h: 10,
            },
            confidence_milli: 900,
        },
        DetectedBox {
            subject: SubjectKey {
                label: "face".to_string(),
                id: Some("b".to_string()),
            },
            rect: BoxRect {
                x: 20,
                y: 20,
                w: 10,
                h: 10,
            },
            confidence_milli: 800,
        },
        DetectedBox {
            subject: SubjectKey {
                label: "face".to_string(),
                id: Some("a".to_string()),
            },
            rect: BoxRect {
                x: 30,
                y: 30,
                w: 10,
                h: 10,
            },
            confidence_milli: 1000,
        },
    ];
    sort_detected_boxes(&mut boxes);
    let keys: Vec<_> = boxes
        .iter()
        .map(|b| (b.subject.label.as_str(), b.subject.id.as_deref()))
        .collect();
    assert_eq!(
        keys,
        [("face", Some("a")), ("face", Some("b")), ("person", None)]
    );
}

#[test]
fn product_validation_refuses_impossible_results() {
    let dir = tempfile::tempdir().unwrap();
    let mut bad = product_in(dir.path());
    bad.analyzer.name.clear();
    assert!(bad.validate().is_err());

    let mut bad = product_in(dir.path());
    bad.sample.key = "not-hex".to_string();
    assert!(bad.validate().is_err());

    let mut bad = product_in(dir.path());
    bad.sample.source.source_arg = "relative.mp4".to_string();
    assert!(bad.validate().is_err());

    let mut bad = product_in(dir.path());
    let ProductResult::MeanLuma { luma_milli } = &mut bad.result else {
        panic!("the fixture is mean luma")
    };
    luma_milli.clear();
    assert!(bad.validate().is_err());

    let mut bad = product_in(dir.path());
    let ProductResult::MeanLuma { luma_milli } = &mut bad.result else {
        panic!("the fixture is mean luma")
    };
    luma_milli[0] = 255_001;
    assert!(bad.validate().is_err());
}

#[test]
fn an_empty_product_store_loads_nothing_and_refuses_writes() {
    let store = ProductStore::empty();
    assert_eq!(store.dir(), None);
    assert!(matches!(
        store.load("a1-0000000000000000"),
        Err(ProductError::NotFound(_))
    ));
    let product = product(Path::new("/media/red.mp4"), 1, 2, 3);
    assert!(matches!(store.import(&product), Err(ProductError::NoStore)));
}
