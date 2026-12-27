//! Matte coverage in work-in-frame and subject-in-frame CV checks.

use super::*;
use crate::timeline::{MatteKey, MatteParams};

fn matte(x: f64, y: f64, w: f64, h: f64) -> Effect {
    Effect::matte(x, y, w, h, 0.0)
}

#[test]
fn work_in_frame_judges_matte_support_and_rejects_image_mattes() {
    let report = report(&[(150, shot(1, 1))]);
    let expect = range(Expectation::WorkInFrame { margin_pct: 5.0 }, 0, 5);

    let inside = project_with(vec![track(vec![clip_with(vec![matte(
        25.0, 25.0, 50.0, 50.0,
    )])])]);
    let outcome = evaluate(&inside, &report, &expect);
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // Before matte coverage this matte-only clip was skipped and passed.
    let touching = project_with(vec![track(vec![clip_with(vec![matte(
        0.0, 0.0, 50.0, 50.0,
    )])])]);
    let outcome = evaluate(&touching, &report, &expect);
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("margin"));

    // A crop that clips the ellipse away leaves no picture support.
    let empty = project_with(vec![track(vec![clip_with(vec![
        matte(0.0, 0.0, 50.0, 50.0),
        Effect::crop(50.0, 0.0, 50.0, 100.0),
    ])])]);
    let outcome = evaluate(&empty, &report, &expect);
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("no picture left"));

    let image = project_with(vec![track(vec![clip_with(vec![Effect::image_matte(
        "mask.png".into(),
    )])])]);
    let outcome = evaluate(&image, &report, &expect);
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("image matte"));

    let twice = project_with(vec![track(vec![clip_with(vec![
        matte(0.0, 0.0, 50.0, 50.0),
        matte(25.0, 25.0, 50.0, 50.0),
    ])])]);
    let outcome = evaluate(&twice, &report, &expect);
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("multiple ellipses"));
}

#[test]
fn work_in_frame_resolves_a_keyed_matte_per_frame() {
    let report = report(&[(150, shot(1, 1))]);
    let keyed = Effect::Matte {
        x: 10.0,
        y: 10.0,
        w: 50.0,
        h: 50.0,
        feather: 0.0,
        keys: vec![MatteKey::new(
            s(2),
            Ease::Linear,
            MatteParams {
                x: 60.0,
                y: 10.0,
                w: 50.0,
                h: 50.0,
                feather: 0.0,
            },
        )],
        origin: s(0),
    };
    let project = project_with(vec![track(vec![clip_with(vec![keyed])])]);
    let expect = Expectation::WorkInFrame { margin_pct: 5.0 };
    let early = evaluate(&project, &report, &range(expect.clone(), 0, 1));
    assert_eq!(early.result, CheckResult::Pass, "{early:?}");
    let late = evaluate(&project, &report, &range(expect, 2, 3));
    assert_eq!(late.result, CheckResult::Fail, "{late:?}");
    assert!(late.detail.unwrap().contains("margin"));
}

#[test]
fn subject_in_frame_checks_box_corners_against_the_matte_ellipse() {
    let report = report_at(s(5), &[(5, shot(1, 1))]);
    let project = project_with(vec![track(vec![clip_with(vec![matte(
        25.0, 25.0, 50.0, 50.0,
    )])])]);

    // Centred box stays inside the inset ellipse.
    let inside = subject_fixture(
        s(5),
        5,
        vec![detected(450_000, 400_000, 100_000, 200_000, 1000)],
    );
    let inside_stores = subject_stores(&inside);
    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&inside.hash(), "face", None, 5.0, 1.0), 0, 1),
        &inside_stores,
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // Box inside the frame/content margin but outside the ellipse corner.
    let outside = subject_fixture(
        s(5),
        5,
        vec![detected(100_000, 100_000, 200_000, 200_000, 1000)],
    );
    let stores = subject_stores(&outside);
    let outcome = evaluate_with(
        &project,
        &report,
        &range(subject(&outside.hash(), "face", None, 5.0, 1.0), 0, 1),
        &stores,
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("matte ellipse"));

    let image = project_with(vec![track(vec![clip_with(vec![Effect::image_matte(
        "mask.png".into(),
    )])])]);
    let outcome = evaluate_with(
        &image,
        &report,
        &range(subject(&inside.hash(), "face", None, 5.0, 1.0), 0, 1),
        &inside_stores,
    );
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("image matte"));
}

#[test]
fn subject_in_frame_tracks_a_moving_matte() {
    let report = report_at(s(30), &[(300, shot(1, 1))]);
    let product = subject_fixture(
        s(30),
        300,
        vec![detected(460_000, 420_000, 80_000, 160_000, 1000)],
    );
    let stores = subject_stores(&product);
    let keyed = Effect::Matte {
        x: 25.0,
        y: 25.0,
        w: 50.0,
        h: 50.0,
        feather: 0.0,
        keys: vec![MatteKey::new(
            s(2),
            Ease::Linear,
            MatteParams {
                x: 60.0,
                y: 25.0,
                w: 50.0,
                h: 50.0,
                feather: 0.0,
            },
        )],
        origin: s(0),
    };
    let project = project_with(vec![track(vec![clip_with(vec![keyed])])]);
    let expect = subject(&product.hash(), "face", None, 5.0, 1.0);
    let early = evaluate_with(&project, &report, &range(expect.clone(), 0, 1), &stores);
    assert_eq!(early.result, CheckResult::Pass, "{early:?}");
    let late = evaluate_with(&project, &report, &range(expect, 2, 3), &stores);
    assert_eq!(late.result, CheckResult::Fail, "{late:?}");
    assert!(late.detail.unwrap().contains("matte ellipse"));
}
