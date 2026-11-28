use super::*;

#[test]
fn validation_refuses_bad_payloads() {
    let cases = [
        (cam(Some(1), Some(2), 0), "exactly one"),
        (cam(None, None, 0), "exactly one"),
        (cam(Some(1), None, -1), "tolerance_frames"),
        (absent(None, None, false, 0), "nothing to be absent"),
        (absent(Some(1), Some(2), true, 0), "at most one"),
        (absent(Some(1), None, true, -1), "tolerance_frames"),
        (
            Expectation::CropStable {
                max_move_pct_per_sec: -1.0,
                hold_size: true,
            },
            "max_move_pct_per_sec",
        ),
        (
            Expectation::CropStable {
                max_move_pct_per_sec: f64::NAN,
                hold_size: true,
            },
            "max_move_pct_per_sec",
        ),
        (Expectation::WorkInFrame { margin_pct: 50.1 }, "margin_pct"),
        (
            Expectation::WorkInFrame {
                margin_pct: f64::INFINITY,
            },
            "margin_pct",
        ),
        (
            Expectation::WordsComplete {
                min_coverage: 1.1,
                transcript: None,
            },
            "min_coverage",
        ),
        (
            Expectation::WordsComplete {
                min_coverage: 1.0,
                transcript: Some("take".into()),
            },
            "content hash",
        ),
        (
            Expectation::SubjectInFrame {
                product: "take".into(),
                asset: 1,
                label: "face".into(),
                subject_id: None,
                margin_pct: 5.0,
                min_confidence: 1.0,
                tolerance_frames: 0,
            },
            "product",
        ),
        (
            Expectation::SubjectInFrame {
                product: "a1-0000000000000000".into(),
                asset: 1,
                label: " ".into(),
                subject_id: None,
                margin_pct: 5.0,
                min_confidence: 1.0,
                tolerance_frames: 0,
            },
            "label",
        ),
        (
            Expectation::SubjectInFrame {
                product: "a1-0000000000000000".into(),
                asset: 1,
                label: "face".into(),
                subject_id: Some(String::new()),
                margin_pct: 5.0,
                min_confidence: 1.0,
                tolerance_frames: 0,
            },
            "subject_id",
        ),
        (
            Expectation::SubjectInFrame {
                product: "a1-0000000000000000".into(),
                asset: 1,
                label: "face".into(),
                subject_id: None,
                margin_pct: 50.1,
                min_confidence: 1.0,
                tolerance_frames: 0,
            },
            "margin_pct",
        ),
        (
            Expectation::SubjectInFrame {
                product: "a1-0000000000000000".into(),
                asset: 1,
                label: "face".into(),
                subject_id: None,
                margin_pct: 5.0,
                min_confidence: 1.1,
                tolerance_frames: 0,
            },
            "min_confidence",
        ),
        (
            Expectation::SubjectInFrame {
                product: "a1-0000000000000000".into(),
                asset: 1,
                label: "face".into(),
                subject_id: None,
                margin_pct: 5.0,
                min_confidence: 1.0,
                tolerance_frames: -1,
            },
            "tolerance_frames",
        ),
        (
            Expectation::NoSliver {
                min_frames: 0,
                asset: None,
            },
            "min_frames",
        ),
    ];
    for (expect, needle) in cases {
        let error = expect
            .validation_error()
            .unwrap_or_else(|| panic!("{} should be refused", expect.name()));
        assert!(error.contains(needle), "{}: {error}", expect.name());
    }
    for ok in [
        cam(Some(1), None, 0),
        absent(None, None, true, 0),
        absent(Some(1), None, true, 0),
        absent(None, Some(1), false, 0),
        Expectation::CropStable {
            max_move_pct_per_sec: 0.0,
            hold_size: false,
        },
        Expectation::WorkInFrame { margin_pct: 50.0 },
        Expectation::SubjectInFrame {
            product: "a1-0000000000000000".into(),
            asset: 1,
            label: "face".into(),
            subject_id: None,
            margin_pct: 0.0,
            min_confidence: 0.0,
            tolerance_frames: 0,
        },
        Expectation::WordsComplete {
            min_coverage: 0.0,
            transcript: None,
        },
        Expectation::WordsComplete {
            min_coverage: 1.0,
            transcript: Some("t1-0000000000000000".into()),
        },
        Expectation::NoSliver {
            min_frames: 1,
            asset: None,
        },
    ] {
        assert_eq!(ok.validation_error(), None, "{}", ok.name());
    }
}

#[test]
fn the_project_refuses_a_source_anchored_expectation() {
    let mut project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let anchor = Anchor::Source {
        source: crate::annotation::SourceRef::Asset { id: 1 },
        time: s(1),
    };
    let error = project
        .add_annotation(
            1,
            AnnotationKind::Expectation {
                expect: cam(Some(1), None, 0),
            },
            anchor,
            Provenance {
                actor: Actor::Human,
                at: 0,
            },
        )
        .expect_err("a source anchor has no frame range to check");
    let message = error.to_string();
    assert!(message.contains("timeline"), "{message}");
}

#[test]
fn a_hand_edited_expectation_is_refused_on_load() {
    let mut project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    project
        .add_annotation(
            1,
            AnnotationKind::Expectation {
                expect: Expectation::WorkInFrame { margin_pct: 5.0 },
            },
            Anchor::Timeline {
                start: ClipPoint {
                    clip: 1,
                    source: s(0),
                },
                end: ClipPoint {
                    clip: 1,
                    source: s(5),
                },
            },
            Provenance {
                actor: Actor::Human,
                at: 0,
            },
        )
        .unwrap();
    let value = serde_json::to_value(&project).unwrap();
    let anchor = value["annotations"][0]["anchor"].clone();

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");

    let mut source_anchored = value.clone();
    source_anchored["annotations"][0]["anchor"] = serde_json::json!({
        "on": "source",
        "source": { "of": "asset", "id": 1 },
        "time": "1/1",
    });
    std::fs::write(&path, source_anchored.to_string()).unwrap();
    let error = Project::load(&path).expect_err("a source anchor has no frames");
    assert!(error.to_string().contains("timeline"), "{error}");

    let mut bad_margin = value;
    bad_margin["annotations"][0]["anchor"] = anchor;
    bad_margin["annotations"][0]["kind"]["expect"]["margin_pct"] = 80.0.into();
    std::fs::write(&path, bad_margin.to_string()).unwrap();
    let error = Project::load(&path).expect_err("margin 80 is out of range");
    assert!(error.to_string().contains("margin_pct"), "{error}");
}

#[test]
fn an_expectation_round_trips_through_the_annotation_json() {
    let annotation = range(
        Expectation::Cam {
            asset: Some(1),
            group: None,
            tolerance_frames: 2,
        },
        0,
        5,
    );
    let value = serde_json::to_value(&annotation).unwrap();
    assert_eq!(value["kind"]["kind"], "expectation");
    assert_eq!(value["kind"]["expect"]["check"], "cam");
    assert_eq!(value["kind"]["expect"]["asset"], 1);
    assert_eq!(value["kind"]["expect"]["tolerance_frames"], 2);
    assert!(
        value["kind"]["expect"].get("group").is_none(),
        "None fields stay out of the file: {value}"
    );
    let back: Annotation = serde_json::from_value(value).unwrap();
    assert_eq!(back, annotation);

    // Defaults are part of the wire contract.
    let defaults: Expectation = serde_json::from_value(serde_json::json!({
        "check": "work_in_frame"
    }))
    .unwrap();
    assert_eq!(defaults, Expectation::WorkInFrame { margin_pct: 5.0 });
    let defaults: Expectation = serde_json::from_value(serde_json::json!({
        "check": "no_sliver"
    }))
    .unwrap();
    assert_eq!(
        defaults,
        Expectation::NoSliver {
            min_frames: 2,
            asset: None
        }
    );
}

#[test]
fn unknown_payload_fields_are_refused() {
    let bad = serde_json::json!({ "check": "cam", "asset": 1, "bogus": true });
    assert!(serde_json::from_value::<Expectation>(bad).is_err());
}

#[test]
fn a_check_report_summarises_its_outcomes() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let report = report(&[(150, shot(1, 1))]);
    // Resolving acknowledges a verdict; it does not waive the check.
    let mut acknowledged = range(cam(Some(2), None, 0), 0, 5);
    acknowledged.status = AnnotationStatus::Resolved;
    let checks = vec![
        evaluate(&project, &report, &range(cam(Some(1), None, 0), 0, 5)),
        evaluate(&project, &report, &acknowledged),
        evaluate(
            &project,
            &report,
            &range(
                Expectation::WordsComplete {
                    min_coverage: 1.0,
                    transcript: Some("t1-0000000000000000".into()),
                },
                0,
                5,
            ),
        ),
    ];
    let report = CheckReport::new(&report, checks);
    assert_eq!(report.sequence(), 1, "the report's own sequence");
    assert_eq!(report.summary().pass, 1);
    assert_eq!(report.summary().fail, 1, "resolved still fails");
    assert_eq!(report.summary().unverifiable, 1);
    assert_eq!(report.report().frame_count, 150);
    assert_eq!(report.report().revision, 0);
    assert_eq!(report.checks().len(), 3);
    assert_eq!(report.checks()[1].status, AnnotationStatus::Resolved);
    let json = serde_json::to_value(&report).unwrap();
    assert!(json.get("sequence").is_none(), "no duplicate sequence");
    assert_eq!(json["summary"]["fail"], 1);
    assert_eq!(json["checks"][1]["result"], "fail");
    assert_eq!(json["checks"][0]["status"], "open");
    assert_eq!(json["checks"][1]["status"], "resolved");
    assert_eq!(
        json["checks"][0]["span"],
        serde_json::json!({ "start": "0/1", "end": "5/1" })
    );
    let back: CheckReport = serde_json::from_value(json).unwrap();
    assert_eq!(back, report, "the reply round-trips through the wire");
}
