//! Annotation actions: sequence anchors grid to the project frame rate.

use super::*;
use crate::annotation::AnnotationKind;

#[test]
fn annotation_add_sequence_grids_at_to_the_project_fps() {
    let mut p = fixture();
    let mut reg = None;
    let mut h = History::default();
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::AnnotationAddSequence {
            at: 1.01,
            kind: AnnotationKind::Marker {
                text: Some("Intro".into()),
            },
        },
        0.0,
    )
    .unwrap();
    assert!(out.changed, "{out:?}");
    assert_eq!(p.annotations.len(), 1);
    match p.annotations[0].anchor {
        crate::annotation::Anchor::Sequence { time } => {
            assert_eq!(
                time,
                Seconds::from_integer(1),
                "1.01 s snaps to frame 30 at 30 fps"
            );
        }
        ref other => panic!("unexpected anchor {other:?}"),
    }
}
