use super::*;

#[test]
fn add_assets_with_group_rolls_back_when_a_part_has_no_duration() {
    let mut doc = document();
    let before = doc.project.clone();
    let depth = doc.depth();
    // `probe` with no duration mirrors a container ffprobe can't time.
    let mut nodur = probe("4");
    nodur.format.duration = None;
    let files: Vec<std::path::PathBuf> = vec!["/media/a.mp4".into(), "/media/nodur.webm".into()];
    let err = doc
        .add_assets_with_group(
            vec![(files[0].clone(), probe("4")), (files[1].clone(), nodur)],
            0,
            "CAM 3",
            files,
        )
        .expect_err("no duration refuses the group");
    assert!(err.to_string().contains("no known duration"), "{err}");
    assert_eq!(doc.depth(), depth, "no history entry survives");
    assert_eq!(
        without_revision(&doc.project),
        without_revision(&before),
        "pool and timeline are restored"
    );
    // The batch is closed, so later writes still record.
    let ids = doc
        .add_assets(vec![("/media/b.mp4".into(), probe("3"))], 0)
        .expect("assets");
    assert_eq!(ids.len(), 1);
    assert_eq!(doc.depth(), depth + 1);
    doc.undo().expect("undo the later batch");
    assert_eq!(doc.depth(), depth, "the next batch undoes as one entry");
}

#[test]
fn add_assets_with_group_rolls_back_when_the_group_is_refused() {
    let mut doc = document();
    let before = doc.project.clone();
    let depth = doc.depth();
    let files: Vec<std::path::PathBuf> = vec!["/media/a.mp4".into(), "/media/zero.mp4".into()];
    let err = doc
        .add_assets_with_group(
            vec![
                (files[0].clone(), probe("4")),
                (files[1].clone(), probe("0")),
            ],
            0,
            "BAD",
            files,
        )
        .expect_err("a zero-length part is invalid");
    assert!(err.to_string().contains("media group"), "{err}");
    assert_eq!(doc.depth(), depth, "no history entry survives");
    assert_eq!(
        without_revision(&doc.project),
        without_revision(&before),
        "the asset batch is rolled back with the group"
    );
}

#[test]
fn add_assets_rolls_back_and_records_nothing_on_id_exhaustion() {
    let last = u32::MAX - 1;
    let mut project = Project::new();
    project
        .add_asset("/media/a.mp4".into(), probe("5"))
        .expect("asset");
    project.media[0].id = last - 1;
    let mut doc = Document::new(project);
    let before = doc.project.media.clone();
    let revision = doc.revision();
    let err = doc
        .add_assets(
            vec![
                ("/media/b.mp4".into(), probe("5")),
                ("/media/c.mp4".into(), probe("5")),
            ],
            0,
        )
        .expect_err("the second asset would take the reserved id");
    assert!(matches!(
        err,
        EditError::Project(ProjectError::IdExhausted("asset", id)) if id == last
    ));
    assert_eq!(doc.project.media, before, "the batch is rolled back");
    assert_eq!(doc.depth(), 0, "no history entry survives");
    assert_eq!(
        doc.revision(),
        revision,
        "a refused batch is not a model write"
    );
}

#[test]
fn add_asset_refuses_without_recording_at_the_last_legal_id() {
    let last = u32::MAX - 1;
    let mut project = Project::new();
    project
        .add_asset("/media/a.mp4".into(), probe("5"))
        .expect("asset");
    project.media[0].id = last;
    let mut doc = Document::new(project);
    let before = doc.project.media.clone();
    let revision = doc.revision();
    assert!(matches!(
        doc.add_asset("/media/b.mp4".into(), probe("5"), 0),
        Err(EditError::Project(ProjectError::IdExhausted("asset", id))) if id == last
    ));
    assert_eq!(doc.project.media, before);
    assert_eq!(doc.depth(), 0);
    assert_eq!(doc.revision(), revision);
}

#[test]
fn default_document_has_a_usable_history() {
    let doc = Document::default();
    assert_eq!(doc.project().active_id(), 1);
    assert!(!doc.can_undo());
    assert_eq!(doc.depth(), 0);
}

#[test]
fn adding_a_sequence_rejects_a_non_positive_rate_before_mutating() {
    let mut doc = document();
    let before = doc.project.sequences.len();
    assert!(matches!(
        doc.add_sequence("Zero", Some(Seconds::from_integer(0)), None),
        Err(ProjectError::NonPositiveFps(2))
    ));
    assert_eq!(doc.project.sequences.len(), before);
    assert_eq!(doc.revision(), 0, "a refused add is not a model write");
}

#[test]
fn an_exhausted_sequence_id_refuses_before_mutating() {
    let mut doc = document();
    doc.project.sequences[0].id = u32::MAX;
    doc.select_sequence(u32::MAX).unwrap();
    let before = doc.project.clone();
    let revision = doc.revision();
    assert!(matches!(
        doc.add_sequence("Next", None, None),
        Err(ProjectError::IdExhausted("sequence", u32::MAX))
    ));
    assert_eq!(doc.project.sequences.len(), before.sequences.len());
    assert_eq!(doc.project.active_id(), u32::MAX);
    assert_eq!(
        doc.revision(),
        revision,
        "a refused add is not a model write"
    );
    assert_eq!(doc.depth(), 0, "the history gained no entry");
}

#[test]
fn deriving_a_sequence_starts_a_fresh_history_and_bumps_revision() {
    let mut doc = document();
    let source = doc.project().active_id();
    let revision = doc.revision();
    let id = doc
        .derive_sequence(source, "Copy", None, None)
        .expect("derive");
    assert_eq!(doc.revision(), revision + 1);
    assert_eq!(doc.project().active_id(), source);
    doc.select_sequence(id).unwrap();
    assert_eq!(doc.depth(), 0, "the copy starts with no undo steps");
    let mut register = None;
    doc.edit(&Action::Split { track: 0, at: 1.0 }, 0.0, &mut register)
        .unwrap();
    assert_eq!(doc.depth(), 1);
    doc.select_sequence(source).unwrap();
    assert_eq!(doc.depth(), 0, "the source history is untouched");
    assert_eq!(doc.project().sequence(id).unwrap().manual_edits, 1);
    assert_eq!(doc.project().sequence(source).unwrap().manual_edits, 0);
}

#[test]
fn regenerating_resets_the_target_history_and_is_not_undoable() {
    let mut doc = document();
    let source = doc.project().active_id();
    let id = doc
        .derive_sequence(source, "Copy", None, None)
        .expect("derive");
    // Give the copy its own edit, so the reset has something to drop.
    doc.select_sequence(id).unwrap();
    let mut register = None;
    doc.edit(&Action::Split { track: 0, at: 1.0 }, 0.0, &mut register)
        .unwrap();
    assert_eq!(doc.depth(), 1);
    assert_eq!(doc.project().sequence(id).unwrap().manual_edits, 1);
    let revision = doc.revision();

    // No force: the manual edit gate refuses and changes nothing.
    assert!(matches!(
        doc.regenerate_sequence(id, false),
        Err(ProjectError::SequenceHasManualEdits(sequence, 1)) if sequence == id
    ));
    assert_eq!(doc.revision(), revision);
    assert_eq!(doc.depth(), 1, "the refused write kept the stack");

    let desc = doc.regenerate_sequence(id, true).expect("forced");
    assert!(desc.contains("discarded"), "{desc}");
    assert_eq!(doc.revision(), revision + 1);
    assert_eq!(doc.depth(), 0, "regeneration is not an undo entry");
    assert!(
        !doc.can_undo(),
        "the pre-regeneration edit cannot replay onto the new timeline"
    );
    assert_eq!(doc.project().sequence(id).unwrap().manual_edits, 0);

    // The source sequence keeps its own stack.
    doc.select_sequence(source).unwrap();
    assert_eq!(doc.depth(), 0);
}

#[test]
fn a_derived_sequence_without_manual_edits_regenerates_without_force() {
    let mut doc = document();
    let source = doc.project().active_id();
    let id = doc
        .derive_sequence(source, "Copy", None, None)
        .expect("derive");
    let revision = doc.revision();
    doc.regenerate_sequence(id, false).expect("regenerate");
    assert_eq!(doc.revision(), revision + 1);
    assert_eq!(
        doc.project().sequence(id).unwrap().timeline,
        doc.project().sequence(source).unwrap().timeline
    );
}

#[test]
fn undo_is_scoped_to_the_active_sequence() {
    let mut doc = document();
    let second = second_sequence(&mut doc);
    let batch = edit::split_on(&doc, 0, 1.0).unwrap();
    doc.apply(batch, 0).unwrap();
    assert_eq!(doc.depth(), 1);
    let edited_second = doc.timeline.clone();

    doc.select_sequence(1).unwrap();
    assert_eq!(doc.depth(), 0, "the first sequence's stack is untouched");
    assert!(matches!(doc.undo(), Err(EditError::NothingToUndo)));

    let batch = edit::split_on(&doc, 0, 1.0).unwrap();
    doc.apply(batch, 0).unwrap();
    assert_eq!(doc.depth(), 1);
    doc.undo().unwrap();
    assert_eq!(doc.timeline.video_track().unwrap().segments.len(), 1);
    assert_eq!(
        doc.project.sequence(second).unwrap().timeline,
        edited_second,
        "undoing the first sequence left the second alone"
    );
    assert!(doc.can_redo(), "the first sequence has its redo");

    doc.select_sequence(second).unwrap();
    assert_eq!(doc.depth(), 1, "the second sequence kept its edit");
    assert!(
        !doc.can_redo(),
        "the first sequence's redo did not leak over"
    );
    doc.undo().unwrap();
    assert_eq!(doc.depth(), 0);
    assert_eq!(doc.timeline.video_track().unwrap().segments.len(), 1);
}

#[test]
fn a_pool_edit_belongs_to_the_active_sequences_stack() {
    let mut doc = document();
    let second = second_sequence(&mut doc);
    doc.select_sequence(1).unwrap();
    doc.add_asset("/media/extra.mp4".into(), probe("2"), 0)
        .expect("asset");
    assert_eq!(doc.depth(), 1);
    doc.select_sequence(second).unwrap();
    assert_eq!(doc.depth(), 0, "the pool entry stayed with sequence 1");
    doc.select_sequence(1).unwrap();
    doc.undo().unwrap();
    assert!(
        doc.project
            .asset_by_path(Path::new("/media/extra.mp4"))
            .is_none()
    );
}

#[test]
fn the_sidecar_round_trips_every_sequence() {
    let mut doc = document();
    let second = second_sequence(&mut doc);
    let batch = edit::split_on(&doc, 0, 1.0).unwrap();
    doc.apply(batch, 0).unwrap();
    doc.select_sequence(1).unwrap();
    let batch = edit::split_on(&doc, 0, 1.0).unwrap();
    doc.apply(batch, 0).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path).unwrap();
    doc.save_history(&path).unwrap();
    let loaded = Histories::load(&Histories::sidecar_path(&path)).unwrap();
    assert_eq!(loaded.get(1).unwrap().depth(), 1);
    assert_eq!(loaded.get(second).unwrap().depth(), 1);

    let (project, _) = doc.into_parts();
    let mut reloaded = Document::with_histories(project, loaded);
    assert_eq!(reloaded.depth(), 1);
    reloaded.undo().unwrap();
    reloaded.select_sequence(second).unwrap();
    assert_eq!(reloaded.depth(), 1);
    reloaded.undo().unwrap();
    assert_eq!(reloaded.depth(), 0);
}

#[test]
fn setting_an_export_preset_bumps_once_and_a_no_op_changes_nothing() {
    let mut doc = document();
    let revision = doc.revision();
    let edits = doc.active_sequence().manual_edits;
    let desc = doc
        .set_export_preset(1, ExportPreset::Max)
        .expect("set preset");
    assert!(desc.contains("export preset max"), "{desc}");
    assert_eq!(doc.active_sequence().export_preset, ExportPreset::Max);
    assert_eq!(doc.revision(), revision + 1);
    assert_eq!(doc.active_sequence().manual_edits, edits + 1);
    assert_eq!(doc.depth(), 0, "a settings write is not an undo entry");

    doc.set_export_preset(1, ExportPreset::Max)
        .expect("same tier");
    assert_eq!(doc.revision(), revision + 1, "the no-op did not bump");
    assert_eq!(doc.active_sequence().manual_edits, edits + 1);
}

#[test]
fn pinning_and_inheriting_a_derived_preset_bump_once_and_are_not_undoable() {
    let mut doc = document();
    let id = doc.derive_sequence(1, "Copy", None, None).expect("derive");
    let revision = doc.revision();
    let edits = doc.project.sequence(id).unwrap().manual_edits;

    let desc = doc
        .set_export_preset(id, ExportPreset::Max)
        .expect("pin the tier");
    assert!(desc.contains("export preset max"), "{desc}");
    assert_eq!(doc.revision(), revision + 1);
    assert_eq!(doc.project.sequence(id).unwrap().manual_edits, edits + 1);
    assert_eq!(doc.depth(), 0, "a settings write is not an undo entry");
    assert_eq!(
        doc.project.sequence(id).unwrap().origin,
        crate::SequenceOrigin::Derived {
            from: 1,
            spec: serde_json::json!({ "kind": "copy", "preset": "max" }),
        }
    );

    doc.set_export_preset(id, ExportPreset::Max)
        .expect("same tier");
    assert_eq!(doc.revision(), revision + 1, "the no-op did not bump");
    assert_eq!(doc.project.sequence(id).unwrap().manual_edits, edits + 1);

    let desc = doc.inherit_export_preset(id).expect("drop the pin");
    assert!(desc.contains("inherited"), "{desc}");
    assert_eq!(doc.revision(), revision + 2);
    assert_eq!(doc.project.sequence(id).unwrap().manual_edits, edits + 2);
    assert_eq!(doc.depth(), 0, "inherit is a settings write too");
    assert_eq!(
        doc.project.sequence(id).unwrap().origin,
        crate::SequenceOrigin::Derived {
            from: 1,
            spec: serde_json::json!({ "kind": "copy" }),
        }
    );
    doc.inherit_export_preset(id).expect("already inherited");
    assert_eq!(
        doc.revision(),
        revision + 2,
        "a repeated inherit is a no-op"
    );
}

#[test]
fn setting_a_fit_bumps_once_and_is_not_undoable() {
    let mut doc = document();
    let revision = doc.revision();
    let edits = doc.active_sequence().manual_edits;
    assert_eq!(doc.active_sequence().fit, crate::Fit::Stretch);
    let desc = doc.set_fit(1, crate::Fit::Cover).expect("set fit");
    assert!(desc.contains("fit cover"), "{desc}");
    assert_eq!(doc.active_sequence().fit, crate::Fit::Cover);
    assert_eq!(doc.revision(), revision + 1);
    assert_eq!(doc.active_sequence().manual_edits, edits + 1);
    assert_eq!(doc.depth(), 0, "a settings write is not an undo entry");

    doc.set_fit(1, crate::Fit::Cover).expect("same fit");
    assert_eq!(doc.revision(), revision + 1, "the no-op did not bump");
    assert_eq!(doc.active_sequence().manual_edits, edits + 1);
}

#[test]
fn filling_the_sequence_settings_bumps_the_revision_once() {
    let mut doc = Document::new(Project::new());
    let before = doc.revision();
    doc.set_sequence(Some(Seconds::new(30, 1)), None).unwrap();
    assert_eq!(doc.revision(), before + 1, "filling fps is a model write");
    doc.set_sequence(Some(Seconds::new(24, 1)), None).unwrap();
    assert_eq!(
        doc.revision(),
        before + 1,
        "an already-filled sequence is not rewritten"
    );
}

#[test]
fn setting_an_audio_source_bumps_once_and_a_same_value_pin_does_not() {
    let mut doc = document();
    let id = doc
        .derive_sequence(1, "Copy", None, None)
        .expect("derive a sequence");
    let revision = doc.revision();
    let edits = doc.project.sequence(id).unwrap().manual_edits;
    let desc = doc
        .set_audio_source(id, crate::AudioSource::Tracks)
        .expect("set audio source");
    assert!(desc.contains("audio source tracks"), "{desc}");
    assert_eq!(doc.revision(), revision + 1);
    assert_eq!(doc.project.sequence(id).unwrap().manual_edits, edits + 1);
    assert_eq!(doc.depth(), 0, "a settings write is not an undo entry");

    // The same value pins the derive spec but is not a model change.
    doc.set_audio_source(id, crate::AudioSource::Tracks)
        .expect("same source");
    assert_eq!(doc.revision(), revision + 1, "the pin did not bump");
    assert_eq!(doc.project.sequence(id).unwrap().manual_edits, edits + 1);
    let origin = &doc.project.sequence(id).unwrap().origin;
    let crate::SequenceOrigin::Derived { spec, .. } = origin else {
        panic!("the copy is derived");
    };
    assert_eq!(spec["audio_source"], "tracks");
}

#[test]
fn renaming_a_sequence_bumps_the_revision_but_not_manual_edits() {
    let mut doc = document();
    let id = second_sequence(&mut doc);
    let revision = doc.revision();
    let edits = doc.project.sequence(id).unwrap().manual_edits;
    let desc = doc.rename_sequence(id, "Vertical").expect("rename");
    assert!(desc.contains("Vertical"), "{desc}");
    assert_eq!(doc.project.sequence(id).unwrap().name, "Vertical");
    assert_eq!(doc.revision(), revision + 1);
    assert_eq!(
        doc.project.sequence(id).unwrap().manual_edits,
        edits,
        "a rename does not invalidate a derived timeline"
    );
    assert_eq!(doc.depth(), 0, "a rename is not undoable");
    assert!(doc.rename_sequence(id, "  ").is_err(), "empty name refused");
}

#[test]
fn removing_a_sequence_drops_its_annotations_and_history() {
    let mut doc = document();
    let second = second_sequence(&mut doc);
    doc.project.annotations.push(crate::annotation::Annotation {
        id: 1,
        sequence: second,
        kind: crate::annotation::AnnotationKind::Note {
            text: "placeholder".into(),
        },
        anchor: crate::annotation::Anchor::Timeline {
            start: crate::annotation::ClipPoint {
                clip: 2,
                source: Seconds::from_integer(0),
            },
            end: crate::annotation::ClipPoint {
                clip: 2,
                source: Seconds::from_integer(0),
            },
        },
        provenance: crate::provenance::Provenance::now(&crate::provenance::Actor::Human),
        status: crate::annotation::AnnotationStatus::Open,
    });
    let mut register = None;
    doc.edit(&Action::Split { track: 0, at: 1.0 }, 0.0, &mut register)
        .expect("split the second sequence");
    assert!(doc.depth() > 0, "the second sequence has a stack");

    let desc = doc.remove_sequence(second).expect("remove");
    assert!(desc.contains("removed"), "{desc}");
    assert_eq!(doc.project.sequences.len(), 1);
    assert_eq!(doc.project.active_id(), 1, "the survivor becomes active");
    assert!(doc.project.sequence(second).is_none());
    assert!(
        doc.project
            .annotations
            .iter()
            .all(|annotation| annotation.sequence != second),
        "the removed sequence's annotations are gone"
    );
    assert!(
        doc.histories().get(second).is_none(),
        "the removed sequence's stack is gone"
    );
    assert!(
        doc.remove_sequence(1).is_err(),
        "the last sequence is refused"
    );
}

#[test]
fn set_sequence_refuses_zero_and_oversized_fps() {
    let mut doc = Document::new(Project::new());
    let revision = doc.revision();
    let zero = doc
        .set_sequence(Some(Seconds::from_integer(0)), None)
        .expect_err("zero fps must be refused");
    assert!(
        matches!(zero, ProjectError::NonPositiveFps(1)),
        "unexpected error: {zero}"
    );
    let huge = doc
        .set_sequence(Some(Seconds::from_integer(i64::MAX)), None)
        .expect_err("over-ceiling fps must be refused");
    assert!(
        matches!(huge, ProjectError::FpsTooLarge(1)),
        "unexpected error: {huge}"
    );
    assert!(doc.project.fps.is_none(), "refusal left fps unset");
    assert_eq!(doc.revision(), revision, "refusal did not bump revision");

    doc.set_sequence(
        Some(Seconds::new(30000, 1001)),
        Some(crate::project::VideoSettings {
            width: 320,
            height: 240,
        }),
    )
    .expect("valid fps/canvas still adopted");
    assert_eq!(doc.project.fps, Some(Seconds::new(30000, 1001)));
}
