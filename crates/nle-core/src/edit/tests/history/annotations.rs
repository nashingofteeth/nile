//! Annotation changes, including their timeline reanchoring.

use super::*;

#[test]
fn annotations_are_undoable() {
    use crate::annotation::{Anchor, AnnotationKind, SourceRef};

    let mut p = fixture();
    let mut h = History::default();
    let id = h
        .add_annotation(
            &mut p,
            1,
            AnnotationKind::Note {
                text: "check the cut".into(),
            },
            Anchor::Source {
                source: SourceRef::Asset { id: 1 },
                time: Seconds::from_integer(0),
            },
            7,
        )
        .expect("add annotation");
    assert_eq!(p.annotations.len(), 1);
    assert_eq!(p.annotations[0].id, id);

    let undone = h.undo(&mut p).unwrap();
    assert!(undone.desc.contains("add annotation"), "{}", undone.desc);
    assert_eq!(undone.playhead, 7);
    assert!(p.annotations.is_empty(), "undo removes it");
    h.redo(&mut p).unwrap();
    assert_eq!(p.annotations.len(), 1, "redo restores it");

    let desc = h.remove_annotation(&mut p, 1, id, 0).unwrap();
    assert!(desc.contains("remove annotation"), "{desc}");
    assert!(p.annotations.is_empty());
    h.undo(&mut p).unwrap();
    assert_eq!(p.annotations.len(), 1, "undo restores a removed annotation");

    let (desc, changed) = h.resolve_annotation(&mut p, 1, id, 0).unwrap();
    assert!(changed);
    assert!(desc.contains("resolve annotation"), "{desc}");
    assert_eq!(p.annotations[0].status, crate::AnnotationStatus::Resolved);
    h.undo(&mut p).unwrap();
    assert_eq!(p.annotations[0].status, crate::AnnotationStatus::Open);

    let (_, changed) = h.resolve_annotation(&mut p, 1, id, 0).unwrap();
    assert!(changed);
    h.undo(&mut p).unwrap();
    let (_, changed) = h.resolve_annotation(&mut p, 1, id, 0).unwrap();
    assert!(changed, "still open after the undo");
    let depth = h.depth();
    let (_, changed) = h.resolve_annotation(&mut p, 1, id, 0).unwrap();
    assert!(!changed, "resolving twice is a no-op");
    assert_eq!(h.depth(), depth, "and records no dead history entry");

    let (desc, changed) = h.retitle_annotation(&mut p, 1, id, "renamed", 0).unwrap();
    assert!(changed, "{desc}");
    assert_eq!(p.annotations[0].text(), Some("renamed"));
    h.undo(&mut p).unwrap();
    assert_eq!(p.annotations[0].text(), Some("check the cut"));
    let (_, changed) = h
        .retitle_annotation(&mut p, 1, id, "check the cut", 0)
        .unwrap();
    assert!(!changed, "the same text records nothing");
}

#[test]
fn an_annotation_edit_counts_as_a_manual_edit() {
    use crate::annotation::{Anchor, AnnotationKind, SourceRef};

    let mut p = fixture();
    let mut h = History::default();
    let sequence = p.active_id();
    assert_eq!(p.active_sequence().manual_edits, 0);
    let id = h
        .add_annotation(
            &mut p,
            sequence,
            AnnotationKind::Note {
                text: "keep me".into(),
            },
            Anchor::Source {
                source: SourceRef::Asset { id: 1 },
                time: Seconds::from_integer(0),
            },
            0,
        )
        .unwrap();
    assert_eq!(
        p.active_sequence().manual_edits,
        1,
        "a note arms the same regeneration gate a timeline edit does"
    );
    h.resolve_annotation(&mut p, sequence, id, 0).unwrap();
    h.remove_annotation(&mut p, sequence, id, 0).unwrap();
    assert_eq!(p.active_sequence().manual_edits, 3);
    assert_eq!(
        p.sequence(sequence).unwrap().manual_edits,
        3,
        "the counter follows the edit's sequence, not merely the active one"
    );
}

#[test]
fn annotation_history_refuses_when_the_list_changed_outside() {
    use crate::annotation::{Anchor, AnnotationKind, SourceRef};

    let mut p = fixture();
    let mut h = History::default();
    h.add_annotation(
        &mut p,
        1,
        AnnotationKind::Marker { text: None },
        Anchor::Source {
            source: SourceRef::Asset { id: 1 },
            time: Seconds::from_integer(0),
        },
        0,
    )
    .unwrap();
    // A writer outside the stack (another process, a hand-edited file).
    p.annotations.clear();
    let live = p.annotations.clone();

    assert!(matches!(h.undo(&mut p), Err(EditError::History(_))));
    assert_eq!(p.annotations, live, "failed undo left the list untouched");
}

#[test]
fn a_timeline_annotation_follows_a_ripple_and_undo() {
    use crate::annotation::{Anchor, AnnotationKind, ClipPoint};
    use crate::edit::insert_gap_on;

    let mut p = fixture();
    let mut h = History::default();
    let point = |source: Seconds| ClipPoint { clip: 1, source };
    let id = h
        .add_annotation(
            &mut p,
            1,
            AnnotationKind::Marker { text: None },
            Anchor::Timeline {
                start: point(Seconds::new(3, 2)),
                end: point(Seconds::new(3, 2)),
            },
            0,
        )
        .unwrap();
    assert_eq!(
        p.annotation_span(p.annotation(id).unwrap()),
        Some((Seconds::new(1, 2), Seconds::new(1, 2)))
    );

    // A ripple gap at 0 moves the clip to 1..3; the media anchor follows.
    let batch = insert_gap_on(&p, 0, 0.0, 30).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(
        p.annotation_span(p.annotation(id).unwrap()),
        Some((Seconds::new(3, 2), Seconds::new(3, 2)))
    );

    h.undo(&mut p).unwrap();
    assert_eq!(
        p.annotation_span(p.annotation(id).unwrap()),
        Some((Seconds::new(1, 2), Seconds::new(1, 2)))
    );
}

#[test]
fn a_split_reanchors_and_a_delete_drops_the_annotation_undoably() {
    use crate::annotation::{Anchor, AnnotationKind, ClipPoint};
    use crate::edit::{delete_clip_by_id, split_on};

    let mut p = fixture();
    let mut h = History::default();
    let point = |source: Seconds| ClipPoint { clip: 1, source };
    let id = h
        .add_annotation(
            &mut p,
            1,
            AnnotationKind::Marker { text: None },
            Anchor::Timeline {
                start: point(Seconds::new(5, 2)),
                end: point(Seconds::new(5, 2)),
            },
            0,
        )
        .unwrap();

    // Clip #1 is timeline 0..2, source 1..3; splitting at 1 s leaves the
    // right piece (new id) holding source 2.5.
    let batch = split_on(&p, 0, 1.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let annotation = p.annotation(id).unwrap();
    let Anchor::Timeline { start, .. } = &annotation.anchor else {
        panic!("still a timeline anchor");
    };
    assert_ne!(start.clip, 1, "the note moved to the split-off piece");
    assert_eq!(start.source, Seconds::new(5, 2));
    assert_eq!(
        p.annotation_span(annotation),
        Some((Seconds::new(3, 2), Seconds::new(3, 2)))
    );
    let piece = start.clip;

    let batch = delete_clip_by_id(&p, piece).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert!(p.annotation(id).is_none(), "the note went with its clip");
    assert!(
        h.drain_warnings()
            .iter()
            .any(|w| w.contains("dropped annotation")),
        "the drop is reported"
    );

    h.undo(&mut p).unwrap();
    assert_eq!(
        p.annotation_span(p.annotation(id).unwrap()),
        Some((Seconds::new(3, 2), Seconds::new(3, 2))),
        "undo restores the note with its clip"
    );
}

#[test]
fn a_track_removal_drops_its_annotations_and_undo_restores_them() {
    use crate::annotation::{Anchor, AnnotationKind, ClipPoint};

    let mut p = fixture();
    let mut h = History::default();
    let ti = p.timeline.add_track(TrackKind::Video);
    let mut clip = match p.timeline.tracks[0].segments[0].clone() {
        Segment::Clip(c) => c,
        _ => panic!("fixture starts with a clip"),
    };
    clip.id = 42;
    let at = Seconds::from_integer(1);
    p.timeline.tracks[ti].segments = vec![Segment::Clip(clip)];
    let id = h
        .add_annotation(
            &mut p,
            1,
            AnnotationKind::Marker { text: None },
            Anchor::Timeline {
                start: ClipPoint {
                    clip: 42,
                    source: at,
                },
                end: ClipPoint {
                    clip: 42,
                    source: at,
                },
            },
            0,
        )
        .unwrap();
    let before = p.timeline.tracks.clone();

    h.edit_tracks(&mut p, 0, |p| {
        p.timeline.tracks.remove(ti);
        Ok("remove track".into())
    })
    .unwrap();
    assert!(p.annotation(id).is_none(), "the note went with its track");
    assert!(
        h.drain_warnings()
            .iter()
            .any(|w| w.contains("dropped annotation")),
        "the drop is reported"
    );

    h.undo(&mut p).unwrap();
    assert_eq!(p.timeline.tracks, before, "the track list is restored");
    assert!(
        p.annotation(id).is_some(),
        "undo restores the annotation with its track"
    );
}

#[test]
fn a_track_change_refuses_when_annotations_changed_outside() {
    use crate::annotation::{Anchor, AnnotationKind, ClipPoint};

    let mut p = fixture();
    let mut h = History::default();
    h.add_annotation(
        &mut p,
        1,
        AnnotationKind::Marker { text: None },
        Anchor::Timeline {
            start: ClipPoint {
                clip: 1,
                source: Seconds::new(3, 2),
            },
            end: ClipPoint {
                clip: 1,
                source: Seconds::new(3, 2),
            },
        },
        0,
    )
    .unwrap();
    let batch = split_on(&p, 0, 1.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();

    p.annotations.clear();
    assert!(matches!(h.undo(&mut p), Err(EditError::History(_))));
    assert!(p.annotations.is_empty(), "failed undo left the list alone");
}

#[test]
fn retitling_an_expectation_is_refused() {
    use crate::annotation::{Anchor, AnnotationKind, SourceRef};
    use crate::expect::Expectation;

    let mut p = fixture();
    let mut h = History::default();
    let id = h
        .add_annotation(
            &mut p,
            1,
            AnnotationKind::Note {
                text: "note".into(),
            },
            Anchor::Source {
                source: SourceRef::Asset { id: 1 },
                time: Seconds::from_integer(0),
            },
            0,
        )
        .unwrap();
    p.annotations[0].kind = AnnotationKind::Expectation {
        expect: Expectation::Cam {
            asset: Some(1),
            group: None,
            tolerance_frames: 0,
        },
    };
    assert!(matches!(
        h.retitle_annotation(&mut p, 1, id, "new", 0),
        Err(crate::edit::EditError::AnnotationNotText(_))
    ));
    assert_eq!(p.annotation(id).unwrap().text(), None);
}

// ---------------------------------------------------- sequence markers follow span

use crate::action::{Action, Edge, GapLen, Target};
use crate::annotation::{Anchor, AnnotationKind};
use crate::document::Document;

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

    crate::action::run_action(&mut p, &mut h, &mut None, &Action::Undo, 0.0).unwrap();
    for (id, time) in [
        (before, Seconds::new(5, 2)),
        (start, Seconds::from_integer(3)),
        (inside, Seconds::new(7, 2)),
        (end, Seconds::from_integer(4)),
        (after, Seconds::from_integer(5)),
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
    assert_eq!(marker_time(&p, at), Some(Seconds::from_integer(4)));
    assert_eq!(marker_time(&p, after), Some(Seconds::from_integer(5)));

    crate::action::run_action(&mut p, &mut h, &mut None, &Action::Undo, 0.0).unwrap();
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
