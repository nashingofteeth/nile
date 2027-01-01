use super::super::*;
use super::*;
use crate::testing::{TestProject, probe_report};
use crate::time::Seconds;
use crate::timeline::{Effect, NestedSequence, TransitionKind};

fn nested_project() -> (Project, u32) {
    let mut tp = TestProject::new().with_fps("30");
    let asset = tp.add_media("/media/a.mp4", probe_report("10"));
    let mut p = tp.into_project();
    let video = p.video.clone();
    let child = p.add_sequence("Child", p.fps, video).unwrap();
    p.sequence_mut(child)
        .unwrap()
        .timeline
        .video_track_mut()
        .unwrap()
        .segments = vec![crate::testing::clip(1, asset, 0, 4)];
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Sequence(NestedSequence::new(
        1,
        child,
        Seconds::from_integer(0),
        Seconds::from_integer(4),
    ))];
    (p, child)
}

fn nested_at(p: &Project, index: usize) -> &NestedSequence {
    let Segment::Sequence(n) = &p.timeline.video_track().unwrap().segments[index] else {
        panic!("expected nested at {index}");
    };
    n
}

#[test]
fn nested_split_trim_delete_paste_and_undo_round_trip() {
    let (mut p, child) = nested_project();
    p.validate().unwrap();
    let mut h = History::default();
    let before = p.clone();

    // Split the nested window into two children with fresh right id.
    let batch = split_on(&p, 0, 2.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 2);
    assert_eq!(nested_at(&p, 0).sequence, child);
    assert_eq!(nested_at(&p, 1).sequence_in, Seconds::from_integer(2));
    assert_ne!(nested_at(&p, 0).id, nested_at(&p, 1).id);
    p.validate().unwrap();
    h.undo(&mut p).unwrap();
    assert_eq!(
        p.timeline, before.timeline,
        "undo restores the whole window"
    );
    h.redo(&mut p).unwrap();
    assert_eq!(p.timeline.video_track().unwrap().segments.len(), 2);

    // Trim the right half's tail inward (ripple): window becomes [2..3).
    let batch = trim_segment_on(&p, 0, 1, 3.0, true, true).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(nested_at(&p, 1).sequence_in, Seconds::from_integer(2));
    assert_eq!(nested_at(&p, 1).sequence_out, Seconds::from_integer(3));
    h.undo(&mut p).unwrap();
    assert_eq!(nested_at(&p, 1).sequence_out, Seconds::from_integer(4));

    // Delete the right half leaving a gap, then undo.
    let batch = delete_segment_on(&p, 0, 1, false).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert!(matches!(
        p.timeline.video_track().unwrap().segments[1],
        Segment::Gap(_)
    ));
    h.undo(&mut p).unwrap();
    assert!(matches!(
        p.timeline.video_track().unwrap().segments[1],
        Segment::Sequence(_)
    ));

    // Paste the nested snapshot into a fresh empty parent, which allocates a
    // fresh id, and undo it.
    let snap = Segment::Sequence(NestedSequence::new(
        1,
        child,
        Seconds::from_integer(1),
        Seconds::from_integer(3),
    ));
    let mut q = p.clone();
    q.timeline.video_track_mut().unwrap().segments = Vec::new();
    let mut qh = History::default();
    let batch = paste_ripple_on(&q, 0, &snap, 0.0).unwrap();
    qh.apply(&mut q, batch, 0).unwrap();
    let pasted = nested_at(&q, 0);
    assert_eq!(pasted.id, 1, "fresh id in the empty parent");
    assert_eq!(pasted.sequence, child);
    assert_eq!(pasted.duration(), Seconds::from_integer(2));
    q.validate().unwrap();
    qh.undo(&mut q).unwrap();
    assert!(q.timeline.video_track().unwrap().segments.is_empty());
}

#[test]
fn nested_edit_refuses_speed_effects_transitions_and_extend() {
    let (p, _) = nested_project();
    assert!(matches!(
        set_speed_on(&p, 0, 1, Seconds::new(2, 1)),
        Err(EditError::NestedSpeed)
    ));
    assert!(matches!(
        add_effect_on(&p, 0, 1, Effect::eq(0.0, 1.0, 1.0)),
        Err(EditError::NestedEffects)
    ));
    assert!(matches!(
        extend_edge_on(&p, 0, 1, false, 5.0),
        Err(EditError::NestedExtend)
    ));
    assert!(matches!(
        add_transition_on(
            &p,
            0,
            0.0,
            TransitionKind::Dissolve,
            Seconds::from_integer(1)
        ),
        Err(EditError::NestedTransition) | Err(EditError::NoClip)
    ));
}
