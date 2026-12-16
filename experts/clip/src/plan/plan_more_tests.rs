use super::tests::{candidate, project_with_video};
use super::*;
use nle_core::Anchor;
use nle_core::Fit;
use nle_core::VideoSettings;
use nle_core::timeline::Effect;

#[test]
fn a_derive_plan_aligns_the_keyed_crop_at_29_97() {
    let fps = Seconds::new(30000, 1001);
    let mut project = project_with_video();
    project.active_sequence_mut().fps = Some(fps);
    let key = nle_core::timeline::CropKey::of(
        Seconds::new(1, 2),
        30.0,
        0.0,
        31.640_625,
        100.0,
        nle_core::timeline::Ease::Smoothstep,
    );
    let plan = build_plan_with_crop(&project, candidate(), vec![key]).expect("a keyed plan");
    let Action::AddEffect {
        effect: Effect::Crop { keys, .. },
        ..
    } = &plan.actions[2]
    else {
        panic!("the third action is a crop");
    };
    assert_eq!(
        keys[0].at,
        nle_core::frames_to_seconds(15, fps).expect("15 frames")
    );
}

#[test]
fn the_expectation_anchor_uses_the_frame_clamped_source_end() {
    let mut off_grid = candidate();
    off_grid.end = Seconds::new(249, 100);
    let plan = build_plan(&project_with_video(), off_grid).expect("plan");
    let Anchor::Timeline { end, .. } = plan.expectation.anchor else {
        panic!("a timeline anchor");
    };
    assert_eq!(
        end.source,
        Seconds::from_integer(5) / Seconds::from_integer(2),
        "the clip is clamped to 2.5 s, not the 2.49 s selection end"
    );
}

#[test]
fn sparse_cv_rows_do_not_feed_the_visual_backstops() {
    let mut sparse = crate::frames::FrameSet::new();
    sparse.insert(
        2,
        vec![crate::frames::Frame {
            cam: Some(2),
            t: Some(1.0),
            ..crate::frames::Frame::default()
        }],
    );
    assert!(!frames_have_signal(&sparse));
    let mut work = crate::frames::FrameSet::new();
    work.insert(
        2,
        vec![crate::frames::Frame {
            cam: Some(2),
            t: Some(1.0),
            material: Some(crate::frames::Point {
                x: Some(0.5),
                ..crate::frames::Point::default()
            }),
            ..crate::frames::Frame::default()
        }],
    );
    assert!(frames_have_signal(&work));
}

#[test]
fn a_vertical_source_reframes_the_landscape_plan_to_the_sequence_aspect() {
    let mut project = project_with_video();
    project.media[0].probe.streams[0].width = Some(180);
    project.media[0].probe.streams[0].height = Some(320);
    project.active_sequence_mut().video = Some(VideoSettings {
        width: 320,
        height: 180,
    });
    project.active_sequence_mut().fps = Some(Seconds::from_integer(30));
    let plan = build_plan_aspect(&project, candidate(), Aspect::Landscape).expect("landscape plan");
    let Effect::Crop {
        x,
        y,
        w,
        h,
        keys,
        origin,
    } = plan
        .actions
        .iter()
        .find_map(|action| match action {
            Action::AddEffect {
                effect: effect @ Effect::Crop { .. },
                ..
            } => Some(effect.clone()),
            _ => None,
        })
        .expect("the landscape plan reframes the vertical source")
    else {
        unreachable!("the find matched a crop");
    };
    // 180x320 into 16:9 keeps the full width and crops height: the canvas-space
    // window starts the stack, with fit-aware placement after it.
    assert!((x - 0.0).abs() < f64::EPSILON, "x {x}");
    assert!((w - 100.0).abs() < f64::EPSILON, "w {w}");
    assert!((h - 31.640_625).abs() < 0.001, "h {h}");
    assert!(y > 0.0 && y < 50.0, "centred height window: y {y}");
    assert_eq!(keys.len(), 1, "one head key makes the window fill");
    assert_eq!(keys[0].at, Seconds::from_integer(0));
    assert_eq!(origin, Seconds::from_integer(0));

    // The same source in a sequence of its own aspect needs no crop.
    let mut matched = project.clone();
    matched.active_sequence_mut().video = Some(VideoSettings {
        width: 180,
        height: 320,
    });
    let plan = build_plan_aspect(&matched, candidate(), Aspect::Landscape).expect("landscape plan");
    assert!(
        !plan.actions.iter().any(|action| matches!(
            action,
            Action::AddEffect {
                effect: Effect::Crop { .. },
                ..
            }
        )),
        "a matching aspect is not cropped: {:?}",
        plan.actions
    );
}

#[test]
fn a_wide_source_reframes_to_a_wider_sequence_aspect() {
    // The rule is generic, not vertical-only: 4:3 into a 16:9 sequence keeps
    // the full width and crops height to 75%.
    let mut project = project_with_video();
    project.active_sequence_mut().video = Some(VideoSettings {
        width: 320,
        height: 180,
    });
    project.active_sequence_mut().fps = Some(Seconds::from_integer(30));
    let plan = build_plan_aspect(&project, candidate(), Aspect::Landscape).expect("landscape plan");
    let Effect::Crop { y, w, h, keys, .. } = plan
        .actions
        .iter()
        .find_map(|action| match action {
            Action::AddEffect {
                effect: effect @ Effect::Crop { .. },
                ..
            } => Some(effect.clone()),
            _ => None,
        })
        .expect("a 4:3 source in 16:9 is cropped")
    else {
        unreachable!("the find matched a crop");
    };
    assert!((w - 100.0).abs() < f64::EPSILON, "w {w}");
    assert!((h - 75.0).abs() < 0.001, "h {h}");
    assert!((y - 12.5).abs() < 0.001, "y {y}");
    assert_eq!(keys.len(), 1, "one head key for the target-aspect window");
    let kinds: Vec<&str> = plan
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::AddEffect { effect, .. } => Some(match effect {
                Effect::Crop { .. } => "crop",
                Effect::Offset { .. } => "offset",
                Effect::Scale { .. } => "scale",
                _ => "other",
            }),
            _ => None,
        })
        .collect();
    assert_eq!(kinds, vec!["crop", "scale"], "{:?}", plan.actions);
    let report = crate::audit::audit_plan(&plan, &[], None, 1);
    assert_eq!(report.crop_windows, 1);
    assert!(
        !report
            .findings
            .iter()
            .any(|finding| finding.contains("scaled")),
        "a target-aspect window is not a scale: {:?}",
        report.findings
    );
}

#[test]
fn a_contain_landscape_reframe_overrides_the_fit_to_cover() {
    let mut project = project_with_video();
    project.media[0].probe.streams[0].width = Some(320);
    project.media[0].probe.streams[0].height = Some(240);
    project.active_sequence_mut().video = Some(VideoSettings {
        width: 320,
        height: 180,
    });
    project.active_sequence_mut().fit = Fit::Contain;
    project.active_sequence_mut().fps = Some(Seconds::from_integer(30));
    let plan = build_plan_aspect(&project, candidate(), Aspect::Landscape).expect("landscape plan");
    assert!(
        matches!(
            plan.sequence_plan,
            IntentSequence::Derive {
                fit: Some(Fit::Cover),
                ..
            }
        ),
        "a contain sequence cannot fill a different aspect, so the plan derives cover: {:?}",
        plan.sequence_plan
    );
    let kinds: Vec<&str> = plan
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::AddEffect { effect, .. } => Some(match effect {
                Effect::Crop { .. } => "crop",
                Effect::Offset { .. } => "offset",
                Effect::Scale { .. } => "scale",
                _ => "other",
            }),
            _ => None,
        })
        .collect();
    assert_eq!(kinds, vec!["crop", "scale"], "{:?}", plan.actions);

    // A matching aspect needs no reframe and keeps the inherited contain fit.
    let mut matched = project.clone();
    matched.media[0].probe.streams[0].width = Some(320);
    matched.media[0].probe.streams[0].height = Some(180);
    let plan = build_plan_aspect(&matched, candidate(), Aspect::Landscape).expect("matched plan");
    assert!(matches!(
        plan.sequence_plan,
        IntentSequence::Derive { fit: None, .. }
    ));
    assert!(
        !plan
            .actions
            .iter()
            .any(|action| matches!(action, Action::AddEffect { .. })),
        "no reframe effects for a matching aspect: {:?}",
        plan.actions
    );
}

#[test]
fn an_extreme_vertical_source_still_plans_a_landscape_reframe() {
    let mut project = project_with_video();
    project.media[0].probe.streams[0].width = Some(100);
    project.media[0].probe.streams[0].height = Some(1000);
    project.active_sequence_mut().video = Some(VideoSettings {
        width: 320,
        height: 180,
    });
    project.active_sequence_mut().fps = Some(Seconds::from_integer(30));
    let plan = build_plan_aspect(&project, candidate(), Aspect::Landscape).expect("extreme plan");
    assert!(
        matches!(
            plan.sequence_plan,
            IntentSequence::Derive {
                fit: Some(Fit::Cover),
                ..
            }
        ),
        "stretch falls back to cover when the reframe scale would exceed 1000%: {:?}",
        plan.sequence_plan
    );
    let effects: Vec<&Effect> = plan
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::AddEffect { effect, .. } => Some(effect),
            _ => None,
        })
        .collect();
    assert!(matches!(effects.first(), Some(Effect::Crop { .. })));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Scale { .. }))
    );
    for effect in effects {
        assert_eq!(effect.validation_error(), None, "{effect:?}");
    }
}
