//! Sequence point markers follow the edit's structural timeline span.

use super::*;
use crate::action::{Action, Edge, GapLen, Target, TextLen, TransitionLen};
use crate::annotation::{Anchor, AnnotationKind};
use crate::document::Document;
use crate::timeline::{TextStyle, TransitionKind};

fn sequence_marker(h: &mut History, p: &mut Project, at: Seconds, title: &str) -> u32 {
    let sequence = p.active_id();
    h.add_annotation(
        p,
        sequence,
        AnnotationKind::Marker {
            text: Some(title.to_string()),
        },
        Anchor::Sequence { time: at },
        0,
    )
    .unwrap()
}

fn marker_time(p: &Project, id: u32) -> Option<Seconds> {
    match &p.annotation(id)?.anchor {
        Anchor::Sequence { time } => Some(*time),
        _ => None,
    }
}

#[test]
fn a_head_trim_moves_sequence_markers_and_undo_restores_them() {
    // fixture: clip #1 [0,2) · gap [2,3) · clip #2 [3,5). Trimming clip #2's
    // head to 4 removes [3,4): the marker at 3 stays, 3.5 drops, 4 and 5
    // shift left to 3 and 4, and 2.5 is before the span.
    let mut p = fixture();
    let mut h = History::default();
    let before = sequence_marker(&mut h, &mut p, Seconds::new(5, 2), "before");
    let start = sequence_marker(&mut h, &mut p, Seconds::from_integer(3), "start");
    let inside = sequence_marker(&mut h, &mut p, Seconds::new(7, 2), "inside");
    let end = sequence_marker(&mut h, &mut p, Seconds::from_integer(4), "end");
    let after = sequence_marker(&mut h, &mut p, Seconds::from_integer(5), "after");
    let beyond = sequence_marker(&mut h, &mut p, Seconds::from_integer(6), "beyond");

    crate::action::run_action(
        &mut p,
        &mut h,
        &mut None,
        &Action::TrimIn {
            track: 0,
            at: 4.0,
            ripple: true,
            target: None,
        },
        4.0,
    )
    .unwrap();
    assert!(p.annotation(inside).is_none(), "3.5 is strictly inside");
    assert!(
        h.drain_warnings()
            .iter()
            .any(|w| w.contains("dropped annotation") && w.contains("inside"))
    );
    assert_eq!(marker_time(&p, before), Some(Seconds::new(5, 2)));
    assert_eq!(marker_time(&p, start), Some(Seconds::from_integer(3)));
    assert_eq!(marker_time(&p, end), Some(Seconds::from_integer(3)));
    assert_eq!(marker_time(&p, after), Some(Seconds::from_integer(4)));
    assert_eq!(marker_time(&p, beyond), Some(Seconds::from_integer(5)));

    crate::action::run_action(&mut p, &mut h, &mut None, &Action::Undo, 0.0).unwrap();
    for (id, time) in [
        (before, Seconds::new(5, 2)),
        (start, Seconds::from_integer(3)),
        (inside, Seconds::new(7, 2)),
        (end, Seconds::from_integer(4)),
        (after, Seconds::from_integer(5)),
        (beyond, Seconds::from_integer(6)),
    ] {
        assert_eq!(marker_time(&p, id), Some(time), "undo restores #{id}");
    }
}

#[test]
fn a_tail_trim_moves_sequence_markers_and_undo_restores_them() {
    // fixture clip #1 [0,2); trimming its tail to 1.5 removes [1.5,2).
    let mut p = fixture();
    let mut h = History::default();
    let keep = sequence_marker(&mut h, &mut p, Seconds::new(3, 2), "keep");
    let start = sequence_marker(&mut h, &mut p, Seconds::new(3, 2), "start");
    let inside = sequence_marker(&mut h, &mut p, Seconds::new(7, 4), "inside");
    let end = sequence_marker(&mut h, &mut p, Seconds::from_integer(2), "end");
    let after = sequence_marker(&mut h, &mut p, Seconds::from_integer(5), "after");

    crate::action::run_action(
        &mut p,
        &mut h,
        &mut None,
        &Action::TrimOut {
            track: 0,
            at: 1.5,
            ripple: true,
            target: None,
        },
        1.5,
    )
    .unwrap();
    assert!(p.annotation(inside).is_none(), "1.75 is inside [1.5,2)");
    assert_eq!(marker_time(&p, keep), Some(Seconds::new(3, 2)));
    assert_eq!(marker_time(&p, start), Some(Seconds::new(3, 2)));
    assert_eq!(marker_time(&p, end), Some(Seconds::new(3, 2)));
    assert_eq!(marker_time(&p, after), Some(Seconds::new(9, 2)));

    crate::action::run_action(&mut p, &mut h, &mut None, &Action::Undo, 0.0).unwrap();
    assert_eq!(marker_time(&p, inside), Some(Seconds::new(7, 4)));
    assert_eq!(marker_time(&p, end), Some(Seconds::from_integer(2)));
    assert_eq!(marker_time(&p, after), Some(Seconds::from_integer(5)));
}

#[test]
fn a_gap_insert_shifts_sequence_markers_at_or_after_it() {
    // fixture has a gap [2,3); inserting at 2 grows that gap at its old end
    // (3), so the timeline insertion point is 3, not the raw `--at`.
    let mut p = fixture();
    let mut h = History::default();
    let before = sequence_marker(&mut h, &mut p, Seconds::from_integer(1), "before");
    let raw = sequence_marker(&mut h, &mut p, Seconds::from_integer(2), "raw");
    let at = sequence_marker(&mut h, &mut p, Seconds::from_integer(3), "at");
    let after = sequence_marker(&mut h, &mut p, Seconds::from_integer(4), "after");

    crate::action::run_action(
        &mut p,
        &mut h,
        &mut None,
        &Action::InsertGap {
            track: 0,
            at: 2.0,
            len: GapLen::Frames(30),
        },
        2.0,
    )
    .unwrap();
    assert_eq!(marker_time(&p, before), Some(Seconds::from_integer(1)));
    assert_eq!(marker_time(&p, raw), Some(Seconds::from_integer(2)));
    assert_eq!(marker_time(&p, at), Some(Seconds::from_integer(4)));
    assert_eq!(marker_time(&p, after), Some(Seconds::from_integer(5)));

    crate::action::run_action(&mut p, &mut h, &mut None, &Action::Undo, 0.0).unwrap();
    assert_eq!(marker_time(&p, raw), Some(Seconds::from_integer(2)));
    assert_eq!(marker_time(&p, at), Some(Seconds::from_integer(3)));
    assert_eq!(marker_time(&p, after), Some(Seconds::from_integer(4)));
}

#[test]
fn a_no_length_trim_and_a_local_overlay_edit_leave_markers_put() {
    let mut p = fixture();
    let mut h = History::default();
    let marker = sequence_marker(&mut h, &mut p, Seconds::from_integer(3), "stay");

    // Non-ripple `i`: the trimmed head becomes a gap, timeline length is 5.
    crate::action::run_action(
        &mut p,
        &mut h,
        &mut None,
        &Action::TrimIn {
            track: 0,
            at: 1.0,
            ripple: false,
            target: None,
        },
        1.0,
    )
    .unwrap();
    assert_eq!(marker_time(&p, marker), Some(Seconds::from_integer(3)));

    // A ripple trim on a non-base overlay track is local to that track.
    let mut p = two_track_fixture();
    let mut h = History::default();
    let marker = sequence_marker(&mut h, &mut p, Seconds::from_integer(3), "overlay");
    crate::action::run_action(
        &mut p,
        &mut h,
        &mut None,
        &Action::TrimIn {
            track: 1,
            at: 1.0,
            ripple: true,
            target: None,
        },
        1.0,
    )
    .unwrap();
    assert_eq!(marker_time(&p, marker), Some(Seconds::from_integer(3)));
}

#[test]
fn a_deferred_action_batch_shifts_markers_in_action_order_and_undoes_once() {
    let mut doc = Document::new(fixture());
    doc.edit(
        &Action::AnnotationAddSequence {
            at: 4.0,
            kind: AnnotationKind::Marker {
                text: Some("first".into()),
            },
        },
        0.0,
        &mut None,
    )
    .unwrap();
    let id_of = |doc: &Document, text: &str| -> u32 {
        doc.project()
            .annotations
            .iter()
            .find(|a| a.text() == Some(text))
            .expect("marker")
            .id
    };
    let first = id_of(&doc, "first");

    let outcome = doc
        .edit_actions(
            &[
                Action::InsertGap {
                    track: 0,
                    at: 2.0,
                    len: GapLen::Frames(30),
                },
                Action::AnnotationAddSequence {
                    at: 2.0,
                    kind: AnnotationKind::Marker {
                        text: Some("late".into()),
                    },
                },
                Action::InsertGap {
                    track: 0,
                    at: 0.0,
                    len: GapLen::Frames(30),
                },
            ],
            0.0,
            &mut None,
        )
        .unwrap();
    assert!(outcome.outcome.changed, "{:?}", outcome.outcome);
    assert_eq!(
        marker_time(doc.project(), first),
        Some(Seconds::from_integer(6)),
        "4 -> 5 after the gap at 2, then -> 6 after the gap at 0"
    );
    let late = id_of(&doc, "late");
    assert_eq!(
        marker_time(doc.project(), late),
        Some(Seconds::from_integer(3)),
        "added at 2 after the first gap, then shifted by the second: {late}"
    );

    doc.undo().unwrap();
    assert_eq!(
        marker_time(doc.project(), first),
        Some(Seconds::from_integer(4)),
        "one undo restores the first marker"
    );
    assert!(
        doc.project().annotation(late).is_none(),
        "and removes the marker added in the batch"
    );
}

#[test]
fn other_length_changing_actions_shift_sequence_markers() {
    for case in [
        "delete",
        "paste",
        "speed",
        "extend",
        "range-extract",
        "replace",
    ] {
        let mut p = fixture();
        let asset = p.media[0].id;
        let mut h = History::default();
        let zero = sequence_marker(&mut h, &mut p, Seconds::from_integer(0), "zero");
        let five = sequence_marker(&mut h, &mut p, Seconds::from_integer(5), "five");
        let action = match case {
            "delete" => Action::Delete {
                track: 0,
                target: Target::Clip(1),
                ripple: true,
            },
            "paste" => Action::Paste {
                track: 0,
                at: 0.0,
                ripple: true,
                segment: Some(crate::testing::clip(0, asset, 0, 1)),
            },
            "speed" => Action::SetSpeed {
                track: 0,
                clip: 1,
                rate: Seconds::from_integer(2),
            },
            "extend" => Action::Extend {
                track: 0,
                target: Target::Clip(1),
                edge: Edge::In,
                to: 1.0,
                ripple: true,
            },
            "range-extract" => Action::DeleteRange {
                track: 0,
                start: 1,
                end: 1,
                ripple: true,
            },
            "replace" => Action::ReplaceRange {
                track: 0,
                start: 0.0,
                end: 1.0,
                segments: Vec::new(),
            },
            _ => unreachable!(),
        };
        crate::action::run_action(&mut p, &mut h, &mut None, &action, 0.0)
            .unwrap_or_else(|e| panic!("{case}: {e}"));
        let (zero_want, five_want) = match case {
            "delete" => (0, 3),
            "paste" => (1, 6),
            "speed" | "range-extract" | "replace" | "extend" => (0, 4),
            _ => unreachable!(),
        };
        assert_eq!(
            marker_time(&p, zero),
            Some(Seconds::from_integer(zero_want)),
            "{case}: marker at 0"
        );
        assert_eq!(
            marker_time(&p, five),
            Some(Seconds::from_integer(five_want)),
            "{case}: marker at 5"
        );
        crate::action::run_action(&mut p, &mut h, &mut None, &Action::Undo, 0.0).unwrap();
        assert_eq!(marker_time(&p, zero), Some(Seconds::from_integer(0)));
        assert_eq!(marker_time(&p, five), Some(Seconds::from_integer(5)));
    }
}

fn clip_pair_project() -> Project {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), crate::testing::probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        crate::testing::clip(1, a, 0, 2),
        crate::testing::clip(2, a, 0, 2),
    ];
    p
}

#[test]
fn a_clip_clip_transition_shifts_markers_around_the_seam() {
    let mut p = clip_pair_project();
    let mut h = History::default();
    let keep = sequence_marker(&mut h, &mut p, Seconds::new(3, 2), "keep");
    let seam = sequence_marker(&mut h, &mut p, Seconds::from_integer(2), "seam");
    let inside = sequence_marker(&mut h, &mut p, Seconds::new(9, 4), "inside");
    let end = sequence_marker(&mut h, &mut p, Seconds::new(5, 2), "end");
    let after = sequence_marker(&mut h, &mut p, Seconds::from_integer(3), "after");
    let far = sequence_marker(&mut h, &mut p, Seconds::new(15, 4), "far");

    crate::action::run_action(
        &mut p,
        &mut h,
        &mut None,
        &Action::Transition {
            track: 0,
            at: 2.0,
            kind: Some(TransitionKind::Dissolve),
            len: Some(TransitionLen::Frames(15)),
        },
        2.0,
    )
    .expect("a 0.5 s dissolve");
    assert!(p.annotation(inside).is_none(), "2.25 is inside [2,2.5)");
    assert!(
        h.drain_warnings()
            .iter()
            .any(|w| w.contains("dropped annotation") && w.contains("inside")),
        "the drop is reported"
    );
    assert_eq!(marker_time(&p, keep), Some(Seconds::new(3, 2)));
    assert_eq!(marker_time(&p, seam), Some(Seconds::from_integer(2)));
    assert_eq!(marker_time(&p, end), Some(Seconds::from_integer(2)));
    assert_eq!(marker_time(&p, after), Some(Seconds::new(5, 2)));
    assert_eq!(marker_time(&p, far), Some(Seconds::new(13, 4)));

    crate::action::run_action(&mut p, &mut h, &mut None, &Action::Undo, 0.0).unwrap();
    assert_eq!(marker_time(&p, inside), Some(Seconds::new(9, 4)));
    assert_eq!(marker_time(&p, after), Some(Seconds::from_integer(3)));
    assert_eq!(marker_time(&p, far), Some(Seconds::new(15, 4)));
}

#[test]
fn retiming_a_clip_clip_transition_shifts_and_restores_markers() {
    // Add a 0.5 s dissolve first: A [0,1.5) · blend [1.5,2) · B [2,3.5).
    let mut p = clip_pair_project();
    let mut h = History::default();
    crate::action::run_action(
        &mut p,
        &mut h,
        &mut None,
        &Action::Transition {
            track: 0,
            at: 2.0,
            kind: Some(TransitionKind::Dissolve),
            len: Some(TransitionLen::Frames(15)),
        },
        2.0,
    )
    .unwrap();
    let keep = sequence_marker(&mut h, &mut p, Seconds::new(7, 4), "keep");
    let seam = sequence_marker(&mut h, &mut p, Seconds::from_integer(2), "seam");
    let inside = sequence_marker(&mut h, &mut p, Seconds::new(9, 4), "inside");
    let end = sequence_marker(&mut h, &mut p, Seconds::new(5, 2), "end");
    let after = sequence_marker(&mut h, &mut p, Seconds::from_integer(3), "after");

    crate::action::run_action(
        &mut p,
        &mut h,
        &mut None,
        &Action::Transition {
            track: 0,
            at: 2.0,
            kind: Some(TransitionKind::Dissolve),
            len: Some(TransitionLen::Frames(30)),
        },
        2.0,
    )
    .expect("grow the blend to 1 s");
    assert!(p.annotation(inside).is_none(), "2.25 is inside [2,2.5)");
    assert_eq!(marker_time(&p, keep), Some(Seconds::new(7, 4)));
    assert_eq!(marker_time(&p, seam), Some(Seconds::from_integer(2)));
    assert_eq!(marker_time(&p, end), Some(Seconds::from_integer(2)));
    assert_eq!(marker_time(&p, after), Some(Seconds::new(5, 2)));

    crate::action::run_action(&mut p, &mut h, &mut None, &Action::Undo, 0.0).unwrap();
    assert_eq!(marker_time(&p, inside), Some(Seconds::new(9, 4)));
    assert_eq!(marker_time(&p, after), Some(Seconds::from_integer(3)));
}

#[test]
fn a_non_ripple_paste_past_end_and_add_text_shift_markers() {
    // Overwrite paste at the end appends, so the base timeline grows.
    let mut p = fixture();
    let asset = p.media[0].id;
    let mut h = History::default();
    let before = sequence_marker(&mut h, &mut p, Seconds::from_integer(4), "before");
    let at = sequence_marker(&mut h, &mut p, Seconds::from_integer(5), "at");
    crate::action::run_action(
        &mut p,
        &mut h,
        &mut None,
        &Action::Paste {
            track: 0,
            at: 5.0,
            ripple: false,
            segment: Some(crate::testing::clip(0, asset, 0, 1)),
        },
        5.0,
    )
    .unwrap();
    assert_eq!(marker_time(&p, before), Some(Seconds::from_integer(4)));
    assert_eq!(marker_time(&p, at), Some(Seconds::from_integer(6)));
    crate::action::run_action(&mut p, &mut h, &mut None, &Action::Undo, 0.0).unwrap();
    assert_eq!(marker_time(&p, at), Some(Seconds::from_integer(5)));

    // Adding a text segment at the start inserts a second before the content.
    let mut p = fixture();
    let mut h = History::default();
    let start = sequence_marker(&mut h, &mut p, Seconds::from_integer(0), "start");
    let after = sequence_marker(&mut h, &mut p, Seconds::from_integer(5), "after");
    crate::action::run_action(
        &mut p,
        &mut h,
        &mut None,
        &Action::AddText {
            track: 0,
            at: 0.0,
            len: TextLen::Frames(30),
            text: "title".into(),
            style: TextStyle::default(),
        },
        0.0,
    )
    .unwrap();
    assert_eq!(marker_time(&p, start), Some(Seconds::from_integer(1)));
    assert_eq!(marker_time(&p, after), Some(Seconds::from_integer(6)));
}

#[test]
fn a_range_paste_shifts_markers_like_other_growth() {
    let mut p = fixture();
    let mut h = History::default();
    let mut reg = None;
    let before = sequence_marker(&mut h, &mut p, Seconds::from_integer(4), "before");
    let at = sequence_marker(&mut h, &mut p, Seconds::from_integer(5), "at");
    crate::action::run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::YankRange {
            track: 0,
            start: 0,
            end: 0,
        },
        0.0,
    )
    .unwrap();
    crate::action::run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::PasteRange { track: 0, at: 5.0 },
        5.0,
    )
    .unwrap();
    assert_eq!(marker_time(&p, before), Some(Seconds::from_integer(4)));
    assert_eq!(marker_time(&p, at), Some(Seconds::from_integer(7)));
    crate::action::run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    assert_eq!(marker_time(&p, at), Some(Seconds::from_integer(5)));
}

#[test]
fn a_deferred_batch_drops_a_marker_undoably() {
    let mut doc = Document::new(fixture());
    doc.edit(
        &Action::AnnotationAddSequence {
            at: 1.0,
            kind: AnnotationKind::Marker {
                text: Some("inside".into()),
            },
        },
        0.0,
        &mut None,
    )
    .unwrap();
    doc.edit(
        &Action::AnnotationAddSequence {
            at: 5.0,
            kind: AnnotationKind::Marker {
                text: Some("tail".into()),
            },
        },
        0.0,
        &mut None,
    )
    .unwrap();
    let id_of = |doc: &Document, text: &str| -> u32 {
        doc.project()
            .annotations
            .iter()
            .find(|a| a.text() == Some(text))
            .expect("marker")
            .id
    };
    let inside = id_of(&doc, "inside");
    let tail = id_of(&doc, "tail");
    let outcome = doc
        .edit_actions(
            &[
                Action::Delete {
                    track: 0,
                    target: Target::Clip(1),
                    ripple: true,
                },
                Action::InsertGap {
                    track: 0,
                    at: 3.0,
                    len: GapLen::Frames(30),
                },
            ],
            0.0,
            &mut None,
        )
        .unwrap();
    assert!(
        outcome
            .warnings
            .iter()
            .any(|w| w.contains("dropped annotation") && w.contains("inside")),
        "{:?}",
        outcome.warnings
    );
    assert!(doc.project().annotation(inside).is_none());
    assert_eq!(
        marker_time(doc.project(), tail),
        Some(Seconds::from_integer(4)),
        "5 -> 3 after deleting [0,2), then -> 4 after inserting at 3"
    );
    doc.undo().unwrap();
    assert_eq!(
        marker_time(doc.project(), inside),
        Some(Seconds::from_integer(1))
    );
    assert_eq!(
        marker_time(doc.project(), tail),
        Some(Seconds::from_integer(5))
    );
}

#[test]
fn an_overflowing_marker_shift_drops_with_a_warning_and_undoes() {
    let mut p = fixture();
    let mut h = History::default();
    let huge = Seconds::new(i64::MAX, 1);
    let far = sequence_marker(&mut h, &mut p, huge, "far");
    crate::action::run_action(
        &mut p,
        &mut h,
        &mut None,
        &Action::InsertGap {
            track: 0,
            at: 2.0,
            len: GapLen::Frames(30),
        },
        2.0,
    )
    .unwrap();
    assert!(p.annotation(far).is_none());
    assert!(
        h.drain_warnings()
            .iter()
            .any(|w| w.contains("dropped annotation") && w.contains("overflow")),
        "overflow drop warns"
    );
    crate::action::run_action(&mut p, &mut h, &mut None, &Action::Undo, 0.0).unwrap();
    assert_eq!(marker_time(&p, far), Some(huge));
}

#[test]
fn shrinking_a_clip_clip_transition_inserts_markers_at_the_old_blend_end() {
    // First add a 1 s dissolve at the 2.0 cut: A [0,1) · blend [1,2) · B
    // [2,3). Retiming the blend to 0.5 s inserts 0.5 s at the old blend end
    // (2.0), shifting markers there right.
    let mut p = clip_pair_project();
    let mut h = History::default();
    crate::action::run_action(
        &mut p,
        &mut h,
        &mut None,
        &Action::Transition {
            track: 0,
            at: 2.0,
            kind: Some(TransitionKind::Dissolve),
            len: Some(TransitionLen::Frames(30)),
        },
        2.0,
    )
    .unwrap();
    let keep = sequence_marker(&mut h, &mut p, Seconds::new(3, 2), "keep");
    let at = sequence_marker(&mut h, &mut p, Seconds::from_integer(2), "at");
    let after = sequence_marker(&mut h, &mut p, Seconds::new(5, 2), "after");
    let end = sequence_marker(&mut h, &mut p, Seconds::from_integer(3), "end");

    crate::action::run_action(
        &mut p,
        &mut h,
        &mut None,
        &Action::Transition {
            track: 0,
            at: 2.0,
            kind: Some(TransitionKind::Dissolve),
            len: Some(TransitionLen::Frames(15)),
        },
        2.0,
    )
    .expect("shrink the blend to 0.5 s");
    assert_eq!(marker_time(&p, keep), Some(Seconds::new(3, 2)));
    assert_eq!(marker_time(&p, at), Some(Seconds::new(5, 2)));
    assert_eq!(marker_time(&p, after), Some(Seconds::from_integer(3)));
    assert_eq!(marker_time(&p, end), Some(Seconds::new(7, 2)));

    crate::action::run_action(&mut p, &mut h, &mut None, &Action::Undo, 0.0).unwrap();
    assert_eq!(marker_time(&p, at), Some(Seconds::from_integer(2)));
    assert_eq!(marker_time(&p, after), Some(Seconds::new(5, 2)));
    assert_eq!(marker_time(&p, end), Some(Seconds::from_integer(3)));
}

#[test]
fn an_overwrite_paste_straddling_the_end_grows_at_the_old_end() {
    // Base clip [0,5); pasting a 2 s clip at 4 overwrites [4,5) and appends
    // the extra second at the old end 5, so 4.5 stays on the base and the
    // follower ending at 5 is not shifted.
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (asset, _) = p
        .add_asset("/media/red.mp4".into(), crate::testing::probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![crate::testing::clip(1, asset, 0, 5)];
    let ai = p.timeline.add_track(TrackKind::Audio);
    p.timeline.track_mut(ai).unwrap().segments =
        vec![crate::testing::gap(4), crate::testing::clip(6, asset, 0, 1)];
    let mut h = History::default();
    let inside = sequence_marker(&mut h, &mut p, Seconds::new(9, 2), "inside");
    let end = sequence_marker(&mut h, &mut p, Seconds::from_integer(5), "end");
    crate::action::run_action(
        &mut p,
        &mut h,
        &mut None,
        &Action::Paste {
            track: 0,
            at: 4.0,
            ripple: false,
            segment: Some(crate::testing::clip(0, asset, 0, 2)),
        },
        4.0,
    )
    .unwrap();
    assert_eq!(marker_time(&p, inside), Some(Seconds::new(9, 2)));
    assert_eq!(marker_time(&p, end), Some(Seconds::from_integer(6)));
    let follower = &p.timeline.track(ai).unwrap().segments;
    assert!(
        matches!(&follower[..], [Segment::Gap(g), Segment::Clip(c)]
            if g.duration == Seconds::from_integer(4)),
        "the follower ending at 5 stays put: {follower:?}"
    );
    crate::action::run_action(&mut p, &mut h, &mut None, &Action::Undo, 0.0).unwrap();
    assert_eq!(marker_time(&p, inside), Some(Seconds::new(9, 2)));
    assert_eq!(marker_time(&p, end), Some(Seconds::from_integer(5)));
}
