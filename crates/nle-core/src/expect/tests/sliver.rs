use super::*;

#[test]
fn no_sliver_merges_adjacent_spans_of_one_clip() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    // The overlay's cut split one clip into two spans; neither piece is a
    // sliver on its own only because the run merges them.
    let report = report(&[(1, shot(1, 1)), (1, shot(1, 1)), (149, shot(1, 1))]);
    let outcome = evaluate(
        &project,
        &report,
        &range(
            Expectation::NoSliver {
                min_frames: 2,
                asset: None,
            },
            0,
            5,
        ),
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
}

#[test]
fn no_sliver_fails_a_real_one_frame_clip() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let report = report(&[(75, shot(1, 1)), (1, shot(2, 2)), (74, shot(1, 1))]);
    let outcome = evaluate(
        &project,
        &report,
        &range(
            Expectation::NoSliver {
                min_frames: 2,
                asset: None,
            },
            0,
            5,
        ),
    );
    assert_eq!(outcome.result, CheckResult::Fail);
    let detail = outcome.detail.unwrap();
    assert!(detail.contains("clip #2"), "{detail}");
    assert!(detail.contains("from f75"), "{detail}");
}

#[test]
fn no_sliver_measures_the_whole_shot_at_a_point_anchor() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let report = report(&[(300, shot(1, 1)), (300, shot(2, 2))]);
    // The point sits in a 300-frame run; measuring only the one-frame
    // anchor would wrongly call it a sliver.
    let outcome = evaluate(
        &project,
        &report,
        &point(
            Expectation::NoSliver {
                min_frames: 10,
                asset: None,
            },
            5,
        ),
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
    assert_eq!(outcome.frames, Some((150, 151)), "the point is one frame");
}

#[test]
fn no_sliver_filters_by_asset() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let report = report(&[(1, shot(2, 2)), (30, shot(1, 1)), (29, shot(3, 3))]);
    let filtered = evaluate(
        &project,
        &report,
        &range(
            Expectation::NoSliver {
                min_frames: 2,
                asset: Some(1),
            },
            0,
            2,
        ),
    );
    assert_eq!(filtered.result, CheckResult::Pass, "{filtered:?}");
    let everything = evaluate(
        &project,
        &report,
        &range(
            Expectation::NoSliver {
                min_frames: 2,
                asset: None,
            },
            0,
            2,
        ),
    );
    assert_eq!(everything.result, CheckResult::Fail);
    assert!(everything.detail.unwrap().contains("asset #2"));
}
