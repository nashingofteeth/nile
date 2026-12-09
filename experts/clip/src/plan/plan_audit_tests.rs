//! Plan-level audit checks over generated angle/crop actions.

use super::tests::{candidate, project_with_video};
use super::*;

#[test]
fn audit_windows_stay_inside_each_angle_span() {
    let mut project = project_with_video();
    let mut second = project.media[0].clone();
    second.id = 2;
    second.path = "show CAM 2 01.mp4".into();
    project.media[0].path = "show CAM 1 01.mp4".into();
    project.media.push(second);
    let key = nle_core::timeline::CropKey {
        at: Seconds::from_integer(0),
        x: 30.0,
        y: 0.0,
        w: 31.640_625,
        h: 100.0,
        ease: nle_core::timeline::Ease::Smoothstep,
    };
    let angles = vec![
        crate::angles::AngleSpan {
            asset: 1,
            asset_name: "show CAM 1 01.mp4".into(),
            start: Seconds::new(1, 2),
            end: Seconds::new(3, 2),
        },
        crate::angles::AngleSpan {
            asset: 2,
            asset_name: "show CAM 2 01.mp4".into(),
            start: Seconds::new(3, 2),
            end: Seconds::new(5, 2),
        },
    ];
    let plan =
        build_plan_with_angles(&project, candidate(), angles, vec![key]).expect("an angle plan");
    let report = crate::audit::audit_plan(&plan, &[], None, 1);
    assert_eq!(report.crop_windows, 2, "one window per pasted angle");
    assert!(
        !report
            .findings
            .iter()
            .any(|finding| finding.contains("spans an angle cut")),
        "{:?}",
        report.findings
    );
}
