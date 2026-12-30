use super::*;

#[test]
fn cam_passes_when_every_frame_shows_the_expected_asset() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let report = report(&[(150, shot(1, 1))]);
    let outcome = evaluate(&project, &report, &range(cam(Some(1), None, 0), 0, 5));
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
    assert_eq!(outcome.check, "cam");
    assert_eq!(outcome.frames, Some((0, 150)));
    assert_eq!(
        outcome.span,
        Some(TimeRange {
            start: s(0),
            end: s(5)
        })
    );
}

#[test]
fn cam_fails_on_another_asset_and_names_the_frame() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let report = report(&[(75, shot(1, 1)), (75, shot(2, 2))]);
    let outcome = evaluate(&project, &report, &range(cam(Some(1), None, 0), 0, 5));
    assert_eq!(outcome.result, CheckResult::Fail);
    let detail = outcome.detail.expect("detail");
    assert!(detail.contains("frame 75"), "{detail}");
    assert!(detail.contains("asset #2"), "{detail}");
}

#[test]
fn a_cam_on_a_blend_needs_both_sides_to_match() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let one_side = report(&[(150, blend(7, Some(1), Some(2)))]);
    let outcome = evaluate(&project, &one_side, &range(cam(Some(1), None, 0), 0, 5));
    assert_eq!(outcome.result, CheckResult::Fail, "one matching side");
    let both = report(&[(150, blend(7, Some(1), Some(1)))]);
    let outcome = evaluate(&project, &both, &range(cam(Some(1), None, 0), 0, 5));
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
}

#[test]
fn a_cam_across_a_fade_to_black_fails() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let report = report(&[(150, blend(7, Some(1), None))]);
    let outcome = evaluate(&project, &report, &range(cam(Some(1), None, 0), 0, 5));
    assert_eq!(outcome.result, CheckResult::Fail);
    assert!(outcome.detail.unwrap().contains("black"));
}

#[test]
fn absent_passes_when_the_asset_is_gone() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let report = report(&[(150, shot(2, 2))]);
    let outcome = evaluate(
        &project,
        &report,
        &range(
            Expectation::Absent {
                asset: Some(1),
                group: None,
                black: false,
                tolerance_frames: 0,
            },
            0,
            5,
        ),
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
}

#[test]
fn absent_fails_a_matching_blend_side_and_a_black_frame() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let on_blend = report(&[(150, blend(7, Some(2), Some(1)))]);
    let absent = Expectation::Absent {
        asset: Some(1),
        group: None,
        black: false,
        tolerance_frames: 0,
    };
    let outcome = evaluate(&project, &on_blend, &range(absent, 0, 5));
    assert_eq!(outcome.result, CheckResult::Fail);
    assert!(outcome.detail.unwrap().contains("blend #7"));

    let black_matters = Expectation::Absent {
        asset: Some(1),
        group: None,
        black: true,
        tolerance_frames: 0,
    };
    let report = report(&[(75, shot(2, 2)), (75, FrameSource::Black)]);
    let outcome = evaluate(&project, &report, &range(black_matters.clone(), 0, 5));
    assert_eq!(outcome.result, CheckResult::Fail);
    assert!(outcome.detail.unwrap().contains("frame 75 is black"));
    let outcome = evaluate(
        &project,
        &report,
        &range(
            Expectation::Absent {
                asset: Some(1),
                group: None,
                black: false,
                tolerance_frames: 0,
            },
            0,
            5,
        ),
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
}

#[test]
fn absent_black_alone_passes_a_lit_range_and_fails_a_black_frame() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let black_only = absent(None, None, true, 0);
    let lit = report(&[(150, shot(2, 2))]);
    let outcome = evaluate(&project, &lit, &range(black_only.clone(), 0, 5));
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    let black = report(&[(75, shot(2, 2)), (75, FrameSource::Black)]);
    let outcome = evaluate(&project, &black, &range(black_only, 0, 5));
    assert_eq!(outcome.result, CheckResult::Fail);
    assert!(outcome.detail.unwrap().contains("frame 75 is black"));
}

#[test]
fn a_group_resolves_to_its_part_assets() {
    let mut project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let group = project
        .add_group(
            "CAM 2",
            vec![
                MediaPart {
                    asset: 1,
                    group_start: s(0),
                    file_start: s(0),
                    duration: s(5),
                },
                MediaPart {
                    asset: 2,
                    group_start: s(5),
                    file_start: s(0),
                    duration: s(5),
                },
            ],
        )
        .unwrap();
    let report = report(&[(150, shot(2, 2))]);
    let outcome = evaluate(&project, &report, &range(cam(None, Some(group), 0), 0, 5));
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
    let wrong = evaluate(&project, &report, &range(cam(Some(1), None, 0), 0, 5));
    assert_eq!(wrong.result, CheckResult::Fail);
}

#[test]
fn a_missing_group_is_unverifiable() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let report = report(&[(150, shot(1, 1))]);
    let outcome = evaluate(&project, &report, &range(cam(None, Some(9), 0), 0, 5));
    assert_eq!(outcome.result, CheckResult::Unverifiable);
    assert!(outcome.detail.unwrap().contains("group #9"));
}

#[test]
fn text_cards_are_neither_an_asset_nor_black() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let report = report(&[(150, FrameSource::Text { id: 7 })]);
    let cam_out = evaluate(&project, &report, &range(cam(Some(1), None, 0), 0, 5));
    assert_eq!(cam_out.result, CheckResult::Fail);
    assert!(cam_out.detail.unwrap().contains("text #7"));
    for expectation in [
        absent(None, None, true, 0),
        absent(Some(1), None, true, 0),
        absent(Some(1), None, false, 0),
    ] {
        let absent_out = evaluate(&project, &report, &range(expectation.clone(), 0, 5));
        assert_eq!(
            absent_out.result,
            CheckResult::Pass,
            "{expectation:?}: {absent_out:?}"
        );
        assert_eq!(absent_out.detail, None);
    }
}
