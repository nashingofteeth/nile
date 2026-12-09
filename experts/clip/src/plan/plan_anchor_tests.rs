//! Expectation-anchor clamping: the anchor names the source range the engine
//! actually pastes, including the media-end floor.

use super::tests::{candidate, project_with_video};
use super::*;
use nle_core::Anchor;

#[test]
fn the_expectation_anchor_floors_at_the_media_end() {
    let mut project = project_with_video();
    project.media[0].probe.format.duration = Some("3.49".into());
    let fps = project.media[0].fps().expect("asset fps");
    let mut tail = candidate();
    tail.start = Seconds::from_integer(2);
    tail.end = Seconds::new(349, 100);
    let plan = build_plan(&project, tail).expect("plan");
    let Anchor::Timeline { end, .. } = plan.expectation.anchor else {
        panic!("a timeline anchor");
    };
    assert_eq!(
        end.source,
        Seconds::from_integer(2) + nle_core::frames_to_seconds(44, fps).expect("44 frames"),
        "3.49 s rounds to 45 frames, passes EOF, and floors to 44"
    );
}
