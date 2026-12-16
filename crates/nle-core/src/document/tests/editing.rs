use super::*;

#[test]
fn crop_keys_snap_height_and_stay_inside_the_clip() {
    use crate::timeline::{CropKey, Ease, Effect};

    let mut doc = document();
    let mut register = None;
    doc.edit(
        &crate::Action::AddEffect {
            track: 0,
            clip: 1,
            effect: Effect::Crop {
                x: 0.0,
                y: 0.0,
                w: 100.0,
                h: 100.0,
                keys: Vec::new(),
                origin: Seconds::from_integer(0),
            },
            index: None,
        },
        0.0,
        &mut register,
    )
    .unwrap();
    doc.edit(
        &crate::Action::EffectKey {
            track: 0,
            clip: 1,
            at: 1.0,
            params: crate::action::EffectKeyParams::Crop {
                x: 10.0,
                y: 0.0,
                w: 90.0,
                h: 37.0,
            },
            ease: Ease::Linear,
        },
        0.0,
        &mut register,
    )
    .unwrap();
    let keys = |doc: &Document| -> Vec<CropKey> {
        let Segment::Clip(clip) = &doc.project.timeline.video_track().unwrap().segments[0] else {
            panic!("clip");
        };
        let Effect::Crop { keys, .. } = clip
            .effects
            .iter()
            .find(|effect| matches!(effect, Effect::Crop { .. }))
            .expect("crop")
        else {
            panic!("crop");
        };
        keys.clone()
    };
    let first = keys(&doc);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].h, 40.0, "37 snaps to the 40% rung");
    assert_eq!(first[0].at, Seconds::from_integer(1));

    // A key at the same timeline frame replaces the old one.
    doc.edit(
        &crate::Action::EffectKey {
            track: 0,
            clip: 1,
            at: 1.0,
            params: crate::action::EffectKeyParams::Crop {
                x: 20.0,
                y: 0.0,
                w: 70.0,
                h: 50.0,
            },
            ease: Ease::Linear,
        },
        0.0,
        &mut register,
    )
    .unwrap();
    assert_eq!(
        keys(&doc),
        vec![CropKey::of(
            Seconds::from_integer(1),
            20.0,
            0.0,
            70.0,
            50.0,
            Ease::Linear
        )]
    );

    // Snapping must fit below y, not push the window past the frame.
    doc.edit(
        &crate::Action::EffectKey {
            track: 0,
            clip: 1,
            at: 1.0,
            params: crate::action::EffectKeyParams::Crop {
                x: 0.0,
                y: 62.0,
                w: 50.0,
                h: 38.0,
            },
            ease: Ease::Linear,
        },
        0.0,
        &mut register,
    )
    .unwrap();
    assert_eq!(keys(&doc)[0].h, 33.0, "38 snaps down to fit below y=62");
    assert!(matches!(
        doc.edit(
            &crate::Action::EffectKey {
                track: 0,
                clip: 1,
                at: 1.0,
                params: crate::action::EffectKeyParams::Crop {
                    x: 0.0,
                    y: 95.0,
                    w: 5.0,
                    h: 5.0,
                },
                ease: Ease::Linear,
            },
            0.0,
            &mut register,
        ),
        Err(EditError::CropKeyHeight)
    ));

    assert!(matches!(
        doc.edit(
            &crate::Action::EffectKey {
                track: 0,
                clip: 1,
                at: 2.0,
                params: crate::action::EffectKeyParams::Crop {
                    x: 0.0,
                    y: 0.0,
                    w: 100.0,
                    h: 100.0,
                },
                ease: Ease::Linear,
            },
            0.0,
            &mut register,
        ),
        Err(EditError::EffectKeyOutside("crop"))
    ));
}

#[test]
fn timeline_ranges_resolve_both_ends_and_refuse_a_reverse() {
    use crate::annotation::{Anchor, AnnotationKind, ClipPoint};

    let mut doc = document();
    let mut register = None;
    doc.edit(
        &crate::Action::AnnotationAddAt {
            track: 0,
            at: 0.5,
            to: Some(1.5),
            kind: AnnotationKind::Marker { text: None },
        },
        0.0,
        &mut register,
    )
    .unwrap();
    let Anchor::Timeline { start, end } = &doc.project.annotations[0].anchor else {
        panic!("timeline anchor");
    };
    assert_eq!(
        start,
        &ClipPoint {
            clip: 1,
            source: Seconds::new(1, 2)
        }
    );
    assert_eq!(
        end,
        &ClipPoint {
            clip: 1,
            source: Seconds::new(3, 2)
        }
    );

    // Ending on the clip's tail uses the closed boundary.
    doc.edit(
        &crate::Action::AnnotationAddAt {
            track: 0,
            at: 0.5,
            to: Some(2.0),
            kind: AnnotationKind::Marker { text: None },
        },
        0.0,
        &mut register,
    )
    .unwrap();
    let Anchor::Timeline { end, .. } = &doc.project.annotations[1].anchor else {
        panic!("timeline anchor");
    };
    assert_eq!(end.source, Seconds::from_integer(2));

    assert!(matches!(
        doc.edit(
            &crate::Action::AnnotationAddAt {
                track: 0,
                at: 1.5,
                to: Some(0.5),
                kind: AnnotationKind::Marker { text: None },
            },
            0.0,
            &mut register,
        ),
        Err(EditError::AnnotationRange)
    ));
}

#[test]
fn a_dropped_annotation_is_reported_in_the_outcome() {
    use crate::annotation::{Anchor, AnnotationKind, ClipPoint};

    let mut doc = document();
    doc.add_annotation(
        AnnotationKind::Marker { text: None },
        Anchor::Timeline {
            start: ClipPoint {
                clip: 1,
                source: Seconds::new(1, 2),
            },
            end: ClipPoint {
                clip: 1,
                source: Seconds::new(1, 2),
            },
        },
        0,
    )
    .unwrap();
    let mut register = None;
    let outcome = doc
        .edit(
            &crate::Action::Delete {
                track: 0,
                target: crate::action::Target::Clip(1),
                ripple: false,
            },
            0.0,
            &mut register,
        )
        .unwrap();
    assert!(
        outcome.desc.contains("dropped annotation #1"),
        "{}",
        outcome.desc
    );
    assert!(doc.project.annotations.is_empty());
}

#[test]
fn annotation_undo_is_scoped_to_its_sequence() {
    use crate::annotation::{Anchor, AnnotationKind, SourceRef};

    let mut doc = document();
    let first = doc.project.active_id();
    let second = second_sequence(&mut doc);
    let note = |text: &str| AnnotationKind::Note {
        text: text.to_string(),
    };
    let anchor = || Anchor::Source {
        source: SourceRef::Asset { id: 1 },
        time: Seconds::from_integer(0),
    };

    doc.select_sequence(first).unwrap();
    let one = doc.add_annotation(note("one"), anchor(), 0).unwrap();
    doc.select_sequence(second).unwrap();
    let two = doc.add_annotation(note("two"), anchor(), 0).unwrap();
    assert_eq!(doc.project.annotations.len(), 2);

    // Sequence 1's undo removes only its own note, even though sequence 2
    // added one since.
    doc.select_sequence(first).unwrap();
    doc.undo().expect("sequence 1 still undoes");
    assert_eq!(doc.project.annotations.len(), 1);
    assert_eq!(doc.project.annotations[0].id, two);
    assert!(matches!(
        doc.remove_annotation(two, 0),
        Err(EditError::AnnotationSequence(id, sequence))
            if id == two && sequence == second
    ));

    // Sequence 2's stack is independent.
    doc.select_sequence(second).unwrap();
    doc.undo().expect("sequence 2 still undoes");
    assert!(doc.project.annotations.is_empty());

    doc.redo().unwrap();
    doc.select_sequence(first).unwrap();
    doc.redo().unwrap();
    let mut ids: Vec<u32> = doc.project.annotations.iter().map(|a| a.id).collect();
    ids.sort();
    assert_eq!(
        ids,
        vec![one, two],
        "both redo stacks restore their own note"
    );
}

#[test]
fn a_batch_is_one_undo_step_and_rolls_back_on_failure() {
    let mut doc = document();
    let before = doc.project().clone();
    let before_revision = doc.revision();
    doc.edit_actions(
        &[
            Action::Split { track: 0, at: 1.0 },
            Action::Split { track: 0, at: 1.5 },
        ],
        0.0,
        &mut None,
    )
    .expect("batch");
    assert_eq!(doc.depth(), 1, "the batch is one undo entry");
    assert_eq!(doc.timeline.video_track().unwrap().segments.len(), 3);
    assert!(doc.revision() > before_revision);

    doc.undo().unwrap();
    assert_eq!(without_revision(doc.project()), without_revision(&before));

    doc.redo().unwrap();
    assert_eq!(doc.timeline.video_track().unwrap().segments.len(), 3);

    let revision = doc.revision();
    let depth = doc.depth();
    let failed = doc.edit_actions(
        &[
            Action::Split { track: 0, at: 1.0 },
            Action::Split { track: 0, at: 99.0 },
        ],
        0.0,
        &mut None,
    );
    assert!(failed.is_err(), "the second action must fail");
    assert_eq!(doc.revision(), revision, "a failed batch does not bump");
    assert_eq!(doc.depth(), depth, "a failed batch records nothing");
    assert_eq!(
        doc.timeline.video_track().unwrap().segments.len(),
        3,
        "a failed batch restores the first action"
    );

    assert!(matches!(
        doc.edit_actions(&[], 0.0, &mut None),
        Err(EditError::EmptyBatch)
    ));
    assert!(matches!(
        doc.edit_actions(
            &[Action::Undo, Action::Split { track: 0, at: 1.0 }],
            0.0,
            &mut None
        ),
        Err(EditError::BatchUndoRedo)
    ));
}

#[test]
fn a_batch_is_one_step_even_at_the_history_cap() {
    for start in [crate::edit::MAX_HISTORY - 1, crate::edit::MAX_HISTORY] {
        let mut doc = document();
        let active = doc.project.active_id();
        for i in 0..start {
            doc.histories
                .get_mut(active)
                .add_asset(
                    &mut doc.project,
                    format!("/media/{i}.mp4").into(),
                    probe("2"),
                    0,
                )
                .expect("asset");
        }
        assert_eq!(doc.depth(), start);

        let before = doc.project().clone();
        doc.edit_actions(
            &[
                Action::Split { track: 0, at: 1.0 },
                Action::Split { track: 0, at: 1.5 },
            ],
            0.0,
            &mut None,
        )
        .expect("batch");
        assert_eq!(
            doc.depth(),
            crate::edit::MAX_HISTORY,
            "the cap still holds after grouping"
        );

        let undone = doc.undo().unwrap();
        assert!(
            undone.desc.starts_with("batch:"),
            "the batch survived the cap: {}",
            undone.desc
        );
        assert_eq!(
            doc.timeline.video_track().unwrap().segments.len(),
            1,
            "one undo reversed both actions at start {start}"
        );
        assert_eq!(without_revision(doc.project()), without_revision(&before));
    }
}

#[test]
fn an_edit_is_recorded_and_undone() {
    let mut doc = document();
    let batch = edit::split_on(&doc, 0, 1.0).unwrap();
    doc.apply(batch, 0).unwrap();
    assert_eq!(doc.depth(), 1);
    assert_eq!(doc.timeline.video_track().unwrap().segments.len(), 2);
    doc.undo().unwrap();
    assert_eq!(doc.timeline.video_track().unwrap().segments.len(), 1);
}

#[test]
fn revision_bumps_on_model_changes_not_playhead_saves() {
    let mut doc = document();
    assert_eq!(doc.revision(), 0, "adopting a project does not bump");

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");

    let before = doc.revision();
    doc.set_playhead(1.0);
    doc.save(&path).unwrap();
    assert_eq!(
        doc.revision(),
        before,
        "a playhead-only save leaves the revision alone"
    );

    let batch = edit::split_on(&doc, 0, 1.0).unwrap();
    doc.apply(batch, 0).unwrap();
    assert_eq!(doc.revision(), before + 1);
    doc.undo().unwrap();
    assert_eq!(doc.revision(), before + 2);
    doc.redo().unwrap();
    assert_eq!(doc.revision(), before + 3);

    doc.save(&path).unwrap();
    assert_eq!(Project::load(&path).unwrap().revision, doc.revision());

    let before_asset = doc.revision();
    doc.add_asset("/media/extra.mp4".into(), probe("2"), 0)
        .expect("asset");
    assert_eq!(doc.revision(), before_asset + 1, "a pool add bumps");
}

#[test]
fn the_document_sets_the_history_actor() {
    let mut doc = document();
    doc.set_actor(Actor::Agent("planner".into()));
    let batch = edit::split_on(&doc, 0, 1.0).unwrap();
    doc.apply(batch, 0).unwrap();
    let state = doc.history().state();
    let entry = state.done.last().unwrap();
    assert!(matches!(
        &entry.provenance().actor,
        Actor::Agent(name) if name == "planner"
    ));
}

/// The probe's exact clamp-drop: a clip with in > out is dropped by the frame
/// clamp. That is not a transaction: no revision, depth, manual-edit count or
/// undo entry, and the drop warning still reaches the caller.
#[test]
fn a_clamp_dropped_paste_reports_no_change_and_records_no_history() {
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let (asset, _) = p
        .add_asset("/media/red.mp4".into(), probe("20"))
        .expect("asset");
    let clip = |id, in_, out| {
        Segment::Clip(Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(in_),
            asset_out: Seconds::from_integer(out),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
        })
    };
    p.timeline.video_track_mut().unwrap().segments =
        vec![clip(1, 0, 4), clip(2, 4, 8), clip(3, 8, 12)];
    let mut doc = Document::new(p);
    let revision = doc.revision();
    let depth = doc.history().depth();
    let manual = doc.project().active_sequence().manual_edits;
    let bad = clip(4, 3, 1);
    let mut register = None;

    let out = doc
        .edit(
            &Action::Paste {
                track: 0,
                at: 12.0,
                ripple: true,
                segment: Some(bad),
            },
            12.0,
            &mut register,
        )
        .expect("a dropped paste is not an error");
    assert!(!out.changed, "{}", out.desc);
    assert!(
        out.desc.contains("holds no whole frame — dropped"),
        "the drop warning survives: {}",
        out.desc
    );
    assert_eq!(doc.revision(), revision, "no revision bump");
    assert_eq!(doc.history().depth(), depth, "no undo entry");
    assert_eq!(
        doc.project().active_sequence().manual_edits,
        manual,
        "no manual-edit bump"
    );
    assert_eq!(doc.project.timeline.end(), Seconds::from_integer(12));

    // A normal paste still reports and records the change.
    let good = clip(0, 0, 1);
    let out = doc
        .edit(
            &Action::Paste {
                track: 0,
                at: 12.0,
                ripple: true,
                segment: Some(good),
            },
            12.0,
            &mut register,
        )
        .expect("a whole-frame paste succeeds");
    assert!(out.changed);
    assert_eq!(doc.revision(), revision + 1);
    assert_eq!(doc.history().depth(), depth + 1);
    assert_eq!(doc.project().active_sequence().manual_edits, manual + 1);
    assert_eq!(doc.project.timeline.end(), Seconds::from_integer(13));
}
