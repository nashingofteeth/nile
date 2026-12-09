use super::tests::{candidate, project_with_video};
use super::*;
use nle_core::Anchor;
use nle_core::timeline::Effect;

#[test]
fn a_derive_plan_aligns_the_keyed_crop_at_29_97() {
    let fps = Seconds::new(30000, 1001);
    let mut project = project_with_video();
    project.active_sequence_mut().fps = Some(fps);
    let key = nle_core::timeline::CropKey {
        at: Seconds::new(1, 2),
        x: 30.0,
        y: 0.0,
        w: 31.640_625,
        h: 100.0,
        ease: nle_core::timeline::Ease::Smoothstep,
    };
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
