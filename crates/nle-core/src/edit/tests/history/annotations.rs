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
