use super::*;

#[test]
fn tolerance_trims_one_boundary_frame_from_each_end() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    // 30 frames: a stray frame of another asset at each boundary.
    let report = report(&[(1, shot(2, 2)), (28, shot(1, 1)), (1, shot(2, 2))]);
    let outcome = evaluate(&project, &report, &range(cam(Some(1), None, 1), 0, 1));
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
    assert_eq!(outcome.frames, Some((1, 29)));
    let strict = evaluate(&project, &report, &range(cam(Some(1), None, 0), 0, 1));
    assert_eq!(strict.result, CheckResult::Fail);
}

#[test]
fn a_tolerance_that_swallows_the_span_is_unverifiable() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let report = report(&[(3, shot(2, 2))]);
    let annotation = expectation(cam(Some(1), None, 2), 1, s(0), Seconds::new(1, 10));
    let outcome = evaluate(&project, &report, &annotation);
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("tolerance_frames 2"));
}

#[test]
fn huge_tolerance_and_frame_edge_do_not_overflow() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let report = report(&[(150, shot(1, 1))]);
    let annotation = range(cam(Some(1), None, i64::MAX), 0, 5);
    let outcome = evaluate(&project, &report, &annotation);
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    assert!(
        outcome.detail.unwrap().contains("tolerance_frames"),
        "overflowing tolerance should be refused as unverifiable"
    );
}

#[test]
fn point_span_at_the_frame_edge_is_unverifiable() {
    let fps = Seconds::new(i64::MAX, 86400);
    let mut project = base_project();
    project.fps = Some(fps);
    project.timeline.tracks = vec![track(vec![clip(1, 1, 10)])];
    let report = report_at(fps, &[(1, shot(1, 1))]);
    let mut annotation = point(cam(Some(1), None, 0), 0);
    annotation.anchor = crate::annotation::Anchor::Sequence {
        time: Seconds::from_integer(86400),
    };
    let outcome = evaluate(&project, &report, &annotation);
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    assert!(
        outcome.detail.unwrap().contains("overflows"),
        "an overflowing point frame range must be unverifiable"
    );
}

#[test]
fn a_29_97_range_rounds_with_the_report_builder() {
    let fps = Seconds::new(30000, 1001);
    let mut project = base_project();
    project.fps = Some(fps);
    project.timeline.tracks = vec![track(vec![clip(1, 1, 10)])];
    let report = report_at(fps, &[(1, shot(1, 1)), (29, shot(2, 2))]);
    let frame = Seconds::new(1001, 30000);
    let annotation = expectation(cam(Some(1), None, 0), 1, s(0), frame);
    let outcome = evaluate(&project, &report, &annotation);
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
    assert_eq!(outcome.frames, Some((0, 1)));

    // A range narrower than half a frame rounds to zero width: widen it
    // to one frame instead of checking nothing.
    let hair = expectation(cam(Some(1), None, 0), 1, s(0), Seconds::new(1, 100));
    let outcome = evaluate(&project, &report, &hair);
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
    assert_eq!(outcome.frames, Some((0, 1)));
}

#[test]
fn a_point_anchor_is_exactly_one_frame() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let report = report(&[(151, shot(1, 1)), (149, shot(2, 2))]);
    let outcome = evaluate(&project, &report, &point(cam(Some(1), None, 0), 5));
    assert_eq!(outcome.frames, Some((150, 151)));
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
}

#[test]
fn a_sequence_mismatch_fails_before_the_anchor_is_read() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let report = report(&[(150, shot(1, 1))]);
    let mut annotation = range(cam(Some(1), None, 0), 0, 5);
    annotation.sequence = 2;
    let outcome = evaluate(&project, &report, &annotation);
    assert_eq!(outcome.result, CheckResult::Fail);
    assert_eq!(outcome.detail.unwrap(), "rendered sequence #1, not #2");
}

#[test]
fn a_revision_mismatch_only_blocks_the_project_dependent_checks() {
    let project = project_with(vec![track(vec![Segment::Clip(Clip {
        effects: vec![crop(Vec::new())],
        ..match clip(1, 1, 10) {
            Segment::Clip(clip) => clip,
            _ => unreachable!(),
        }
    })])]);
    let mut report = report(&[(150, shot(1, 1))]);
    report.revision = 1;
    let cam_outcome = evaluate(&project, &report, &range(cam(Some(1), None, 0), 0, 5));
    assert_eq!(cam_outcome.result, CheckResult::Pass);
    for expect in [
        Expectation::CropStable {
            max_move_pct_per_sec: 25.0,
            hold_size: true,
        },
        Expectation::WorkInFrame { margin_pct: 5.0 },
        Expectation::WordsComplete {
            min_coverage: 1.0,
            transcript: None,
        },
    ] {
        let outcome = evaluate(&project, &report, &range(expect.clone(), 0, 5));
        assert_eq!(
            outcome.result,
            CheckResult::Unverifiable,
            "{} at a stale revision",
            expect.name()
        );
        assert!(outcome.detail.unwrap().contains("re-export"));
    }
}

#[test]
fn a_group_cam_needs_the_project_but_an_asset_cam_does_not() {
    let mut project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let group = project
        .add_group(
            "CAM 2",
            vec![MediaPart {
                asset: 1,
                group_start: s(0),
                file_start: s(0),
                duration: s(5),
            }],
        )
        .unwrap();
    let mut report = report(&[(150, shot(1, 1))]);
    report.revision = project.revision + 1;
    let by_asset = evaluate(&project, &report, &range(cam(Some(1), None, 0), 0, 5));
    assert_eq!(by_asset.result, CheckResult::Pass, "report-only");
    let by_group = evaluate(&project, &report, &range(cam(None, Some(group), 0), 0, 5));
    assert_eq!(
        by_group.result,
        CheckResult::Unverifiable,
        "a group edit after the render changes the expected set"
    );
    assert!(by_group.detail.unwrap().contains("re-export"));
}

#[test]
fn a_frame_map_that_ends_early_fails_naming_the_frame() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let short = report(&[(30, shot(1, 1))]);
    let outcome = evaluate(&project, &short, &range(cam(Some(1), None, 0), 0, 5));
    assert_eq!(outcome.result, CheckResult::Fail);
    assert!(
        outcome
            .detail
            .as_deref()
            .unwrap_or("")
            .contains("needs frames 0..150"),
        "{outcome:?}"
    );
    let empty = report(&[]);
    let outcome = evaluate(&project, &empty, &range(cam(Some(1), None, 0), 0, 5));
    assert_eq!(outcome.result, CheckResult::Fail);
    assert!(outcome.detail.unwrap().contains("render has 0 frame(s)"));
}

#[test]
fn a_clamped_check_range_never_passes_a_truncated_render() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let mut report = report(&[(150, shot(1, 1))]);
    report.frame_count = 1; // the file holds one frame, the map claims 150
    let outcome = evaluate(&project, &report, &range(cam(Some(1), None, 0), 0, 5));
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert_eq!(outcome.frames, Some((0, 1)));
    assert!(outcome.detail.unwrap().contains("render has 1 frame(s)"));
}

#[test]
fn a_non_expectation_annotation_is_unverifiable() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let report = report(&[(150, shot(1, 1))]);
    let annotation = Annotation {
        kind: AnnotationKind::Marker { text: None },
        ..range(cam(Some(1), None, 0), 0, 5)
    };
    let outcome = evaluate(&project, &report, &annotation);
    assert_eq!(outcome.result, CheckResult::Unverifiable);
    assert_eq!(outcome.check, "marker");
    assert_eq!(outcome.detail.unwrap(), "not an expectation");
}

#[test]
fn a_transition_payload_is_reachable_from_the_timeline() {
    // A real transition on the track is reported as a blend; the camera
    // check reads the report, so the project need not be consulted.
    let transition = Segment::Transition(crate::timeline::Transition {
        id: 4,
        dur: s(1),
        kind: TransitionKind::Dissolve,
        a: TransitionSource::Clip {
            asset: 1,
            src_in: s(0),
            src_out: s(1),
            effects: Vec::new(),
            owner: None,
        },
        b: TransitionSource::Black,
    });
    let project = project_with(vec![track(vec![clip(1, 1, 2), transition])]);
    let report = report(&[(60, shot(1, 1)), (30, blend(4, Some(1), None))]);
    let outcome = evaluate(&project, &report, &range(cam(Some(1), None, 0), 0, 3));
    assert_eq!(outcome.result, CheckResult::Fail, "the black side fails");
}
