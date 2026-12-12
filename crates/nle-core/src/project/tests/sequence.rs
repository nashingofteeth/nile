use super::*;

#[test]
fn the_playhead_snaps_to_the_grid_and_clamps_into_the_timeline() {
    let mut p = sample_project();
    p.fps = Some(Seconds::new(30000, 1001));
    assert_eq!(p.set_playhead(-5.0), 0.0, "never before the start");
    let last = secs_f64(&p.last_frame());
    assert_eq!(
        p.set_playhead(last + 10.0),
        last,
        "never past the last frame"
    );
    // An off-grid request lands on the project's frame grid.
    let landed = p.set_playhead(1.0005);
    let fps = secs_f64(&p.fps.unwrap());
    let frames = landed * fps;
    assert!(
        (frames - frames.round()).abs() < 1e-6,
        "{landed} s is not on the {fps} fps grid"
    );
    assert_eq!(secs_f64(&p.playhead), landed, "the stored value agrees");
}

#[test]
fn last_frame_is_one_frame_before_the_end_at_a_normal_rate() {
    let mut p = sample_project(); // 5 s: [0..2) + [2..5)
    p.fps = Some(Seconds::from_integer(30));
    assert_eq!(p.timeline.end(), Seconds::from_integer(5));
    assert_eq!(
        p.last_frame(),
        Seconds::new(149, 30),
        "5 s - 1/30 s, exactly"
    );
}

#[test]
fn a_rate_less_last_frame_is_before_the_end() {
    // An audio-only sequence keeps `fps: None`; its cursor grid is whole
    // seconds, so `last_frame` is the last whole second strictly before
    // `end`, not the exclusive end every save clamps against.
    let mut p = sample_project(); // 5 s
    p.fps = None;
    assert_eq!(p.last_frame(), Seconds::from_integer(4));
    assert_eq!(p.set_playhead(99.0), 4.0);
    assert!(p.playhead < p.timeline.end(), "never stores `end`");

    p.timeline.tracks[0].segments = vec![Segment::Gap(Gap {
        duration: Seconds::new(5, 2),
    })];
    assert_eq!(
        p.last_frame(),
        Seconds::from_integer(2),
        "2.5 s floors to 2"
    );
}

#[test]
fn last_frame_falls_back_to_the_end_when_the_inset_is_unrepresentable() {
    let mut p = sample_project(); // 5 s, non-empty
    let end = p.timeline.end();
    p.fps = Some(Seconds::new(i64::MAX, 1));
    // 5 - 1/i64::MAX has a numerator past i64: the exact inset cannot be
    // encoded, so the bound is `end` itself — not 0, not a panic.
    assert_eq!(p.last_frame(), end);
    let landed = p.set_playhead(1.0);
    assert!(landed.is_finite(), "{landed} is not finite");
    assert!(
        (0.0..=secs_f64(&p.last_frame())).contains(&landed),
        "{landed} escaped [0, {end}]"
    );
}

#[test]
fn a_new_project_has_one_root_sequence() {
    assert_eq!(PROJECT_VERSION, 26);
    let p = Project::new();
    assert_eq!(p.revision, 0);
    assert_eq!(p.sequences.len(), 1);
    assert_eq!(p.active_id(), 1);
    assert_eq!(p.active_sequence().name, "Sequence 1");
    assert_eq!(p.active_sequence().origin, SequenceOrigin::Root);
    assert_eq!(p.active_sequence().manual_edits, 0);
    assert!(p.fps.is_none());
    assert!(p.video.is_none());
    assert_eq!(p.audio, AudioSettings::default());
    assert!(!p.audio.is_active(), "audio post is opt-in");
    assert_eq!(p.active_sequence().export_preset, ExportPreset::Balanced);
    assert_eq!(p.timeline.tracks.len(), 1);
}

#[test]
fn a_derived_sequence_copies_the_timeline_but_starts_its_own_session() {
    let mut p = sample_project();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(VideoSettings {
        width: 1920,
        height: 1080,
    });
    p.audio.normalize = true;
    p.playhead = Seconds::from_integer(2);
    let source_timeline = p.timeline.clone();
    let source = p.active_id();
    let clip = match &p.timeline.video_track().unwrap().segments[0] {
        Segment::Clip(clip) => clip.id,
        other => panic!("expected a clip, got {other:?}"),
    };
    let source_expectation = p
        .add_annotation(
            1,
            AnnotationKind::Expectation {
                expect: Expectation::Cam {
                    asset: Some(1),
                    group: None,
                    tolerance_frames: 0,
                },
            },
            Anchor::Timeline {
                start: ClipPoint {
                    clip,
                    source: Seconds::from_integer(0),
                },
                end: ClipPoint {
                    clip,
                    source: Seconds::from_integer(1),
                },
            },
            provenance(),
        )
        .expect("source expectation");
    let id = p
        .derive_sequence(
            source,
            "Vertical",
            Some(Seconds::from_integer(24)),
            Some(VideoSettings {
                width: 1080,
                height: 1920,
            }),
        )
        .unwrap();
    assert_eq!(id, 2);
    assert_eq!(p.active_id(), source, "derive does not switch the session");
    let derived = p.sequence(id).unwrap();
    assert_eq!(
        derived.origin,
        SequenceOrigin::Derived {
            from: source,
            spec: serde_json::json!({
                "kind": "copy",
                "fps": "24/1",
                "video": {"width": 1080, "height": 1920}
            }),
        }
    );
    assert_eq!(derived.timeline, source_timeline);
    assert_eq!(derived.fps, Some(Seconds::from_integer(24)));
    assert_eq!(
        derived.video,
        Some(VideoSettings {
            width: 1080,
            height: 1920
        })
    );
    assert_eq!(derived.audio, p.sequence(source).unwrap().audio);
    assert_eq!(derived.manual_edits, 0);
    assert_eq!(derived.playhead, Seconds::from_integer(0));

    // Expectations are verification, not notes: the copy carries them
    // with a fresh id so a derived render cannot check green-on-nothing.
    let copied: Vec<_> = p
        .annotations
        .iter()
        .filter(|annotation| annotation.sequence == id)
        .collect();
    assert_eq!(copied.len(), 1);
    assert!(
        matches!(copied[0].kind, AnnotationKind::Expectation { .. }),
        "{:?}",
        copied[0]
    );
    assert_ne!(copied[0].id, source_expectation);
    assert_eq!(
        p.annotations
            .iter()
            .filter(|annotation| annotation.sequence == source)
            .count(),
        1,
        "the source keeps its expectation"
    );
    p.validate().expect("the copied expectation is valid");

    // Editing one timeline does not touch the other.
    let mut derived = p.sequence(id).unwrap().clone();
    derived.timeline.video_track_mut().unwrap().segments.clear();
    p.sequence_mut(id).unwrap().timeline = derived.timeline;
    assert!(
        p.sequence(id)
            .unwrap()
            .timeline
            .video_track()
            .unwrap()
            .segments
            .is_empty()
    );
    assert_eq!(
        p.sequence(source).unwrap().timeline,
        source_timeline,
        "the source is untouched"
    );
}

#[test]
fn a_derive_records_only_an_explicit_preset_in_the_spec() {
    let mut p = Project::new();
    let id = p
        .add_sequence_with_preset("Master", None, None, Some(ExportPreset::Max))
        .expect("add");
    let copy = p.derive_sequence(id, "Copy", None, None).expect("derive");
    assert_eq!(
        p.sequence(copy).unwrap().origin,
        SequenceOrigin::Derived {
            from: id,
            spec: serde_json::json!({ "kind": "copy" }),
        },
        "an inherited tier is absence, not a copied value"
    );
    let explicit = p
        .derive_sequence_with_preset(id, "Preview", None, None, Some(ExportPreset::Preview))
        .expect("derive with a tier");
    assert_eq!(
        p.sequence(explicit).unwrap().origin,
        SequenceOrigin::Derived {
            from: id,
            spec: serde_json::json!({ "kind": "copy", "preset": "preview" }),
        },
        "an explicit --preset is recorded so regeneration can keep it"
    );
    assert_eq!(
        p.sequence(explicit).unwrap().export_preset,
        ExportPreset::Preview
    );
}

#[test]
fn a_regeneration_without_a_recorded_preset_tracks_the_source_tier() {
    let mut p = sample_project();
    p.fps = Some(Seconds::from_integer(30));
    let source = p.active_id();
    p.sequence_mut(source).unwrap().export_preset = ExportPreset::Max;
    let id = p
        .derive_sequence(source, "Copy", None, None)
        .expect("derive");
    assert_eq!(
        p.sequence(id).unwrap().export_preset,
        ExportPreset::Max,
        "derive copies the tier"
    );
    // Absence in the spec is "inherit": a source tier change follows through.
    p.sequence_mut(source).unwrap().export_preset = ExportPreset::Preview;
    p.regenerate_sequence(id, false).expect("regenerate");
    assert_eq!(
        p.sequence(id).unwrap().export_preset,
        ExportPreset::Preview,
        "without a recorded preset the copy tracks the source"
    );
}

#[test]
fn a_derive_copies_or_records_a_fit_and_regeneration_follows_it() {
    let mut p = sample_project();
    p.fps = Some(Seconds::from_integer(30));
    p.sequence_mut(1).unwrap().fit = crate::Fit::Contain;
    let copy = p.derive_sequence(1, "Copy", None, None).expect("derive");
    assert_eq!(p.sequence(copy).unwrap().fit, crate::Fit::Contain);
    assert_eq!(
        p.sequence(copy).unwrap().origin,
        SequenceOrigin::Derived {
            from: 1,
            spec: serde_json::json!({ "kind": "copy" }),
        },
        "an inherited fit is absence, not a recorded value"
    );
    let cover = p
        .derive_sequence_with_fit(1, "Cover", None, None, None, Some(crate::Fit::Cover))
        .expect("derive with fit");
    assert_eq!(p.sequence(cover).unwrap().fit, crate::Fit::Cover);
    assert_eq!(
        p.sequence(cover).unwrap().origin,
        SequenceOrigin::Derived {
            from: 1,
            spec: serde_json::json!({ "kind": "copy", "fit": "cover" }),
        }
    );

    // The source changes after the snapshot: the inherited copy follows it,
    // the explicit override does not.
    p.sequence_mut(1).unwrap().fit = crate::Fit::Stretch;
    p.regenerate_sequence(copy, false).expect("regenerate");
    assert_eq!(p.sequence(copy).unwrap().fit, crate::Fit::Stretch);
    p.regenerate_sequence(cover, false).expect("regenerate");
    assert_eq!(
        p.sequence(cover).unwrap().fit,
        crate::Fit::Cover,
        "the recorded override survives a source change"
    );
}

#[test]
fn regenerating_refreshes_a_derived_sequence_from_its_changed_source() {
    let mut p = sample_project();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(VideoSettings {
        width: 640,
        height: 480,
    });
    let source = p.active_id();
    let clip = match &p.timeline.video_track().unwrap().segments[0] {
        Segment::Clip(clip) => clip.id,
        other => panic!("expected a clip, got {other:?}"),
    };
    let source_expectation = p
        .add_annotation(
            source,
            AnnotationKind::Expectation {
                expect: Expectation::Cam {
                    asset: Some(1),
                    group: None,
                    tolerance_frames: 0,
                },
            },
            Anchor::Timeline {
                start: ClipPoint {
                    clip,
                    source: Seconds::from_integer(0),
                },
                end: ClipPoint {
                    clip,
                    source: Seconds::from_integer(1),
                },
            },
            provenance(),
        )
        .expect("source expectation");
    let id = p
        .derive_sequence_with_preset(
            source,
            "Vertical",
            Some(Seconds::from_integer(24)),
            Some(VideoSettings {
                width: 1080,
                height: 1920,
            }),
            Some(ExportPreset::Preview),
        )
        .expect("derive");
    let source_before = p.sequence(source).unwrap().timeline.clone();
    // A manual note on the copy is not an expectation; regeneration drops it
    // (see the model doc: the simple contract).
    p.add_annotation(
        id,
        AnnotationKind::Note {
            text: "keep me?".into(),
        },
        Anchor::Source {
            source: SourceRef::Asset { id: 1 },
            time: Seconds::from_integer(0),
        },
        provenance(),
    )
    .expect("target note");

    // Now the source changes: a split, a new rate/canvas and audio post.
    let batch = edit::split_on(&p, 0, 1.0).unwrap();
    History::default().apply(&mut p, batch, 0).unwrap();
    p.sequence_mut(source).unwrap().fps = Some(Seconds::from_integer(25));
    p.sequence_mut(source).unwrap().video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    p.sequence_mut(source).unwrap().audio.normalize = true;
    let changed = p.sequence(source).unwrap().timeline.clone();
    assert_ne!(changed, source_before);
    p.sequence_mut(id).unwrap().playhead = Seconds::from_integer(1);
    let active_before = p.active_id();

    let desc = p.regenerate_sequence(id, false).expect("regenerate");
    assert!(desc.contains("regenerated from #1"), "{desc}");

    let target = p.sequence(id).unwrap();
    assert_eq!(target.id, id);
    assert_eq!(target.name, "Vertical");
    assert_eq!(p.active_id(), active_before, "regeneration does not switch");
    assert_eq!(target.timeline, changed, "the current source timeline");
    assert_eq!(
        target.fps,
        Some(Seconds::from_integer(24)),
        "the recorded --fps override survives a source change"
    );
    assert_eq!(
        target.video,
        Some(VideoSettings {
            width: 1080,
            height: 1920
        }),
        "the recorded --size override survives a source change"
    );
    assert_eq!(
        target.export_preset,
        ExportPreset::Preview,
        "the recorded --preset override survives a source change"
    );
    assert!(
        target.audio.normalize,
        "audio post is copied from the current source"
    );
    assert_eq!(target.manual_edits, 0);
    assert_eq!(
        target.playhead,
        Seconds::from_integer(1),
        "an in-range target playhead is preserved"
    );

    // All target annotations are replaced by fresh source expectations.
    let target_annotations: Vec<_> = p.annotations_for(id).collect();
    assert_eq!(target_annotations.len(), 1);
    assert!(
        matches!(
            target_annotations[0].kind,
            AnnotationKind::Expectation { .. }
        ),
        "the target note was dropped and the expectation refreshed"
    );
    assert_ne!(target_annotations[0].id, source_expectation);
    assert_eq!(
        p.annotations_for(source).count(),
        1,
        "the source keeps exactly its own expectation"
    );
    let source_ids: Vec<u32> = p.annotations_for(source).map(|a| a.id).collect();
    assert!(!source_ids.contains(&target_annotations[0].id), "fresh id");
    p.validate().expect("the regenerated project is valid");
}

#[test]
fn regeneration_refuses_manual_edits_without_force_and_changes_nothing() {
    let mut p = sample_project();
    p.fps = Some(Seconds::from_integer(30));
    let id = p.derive_sequence(1, "Copy", None, None).expect("derive");
    p.sequence_mut(id).unwrap().manual_edits = 2;
    p.sequence_mut(id).unwrap().playhead = Seconds::from_integer(1);
    let before = p.clone();
    let error = p.regenerate_sequence(id, false).expect_err("manual edits");
    assert!(matches!(
        error,
        ProjectError::SequenceHasManualEdits(sequence, 2) if sequence == id
    ));
    assert_eq!(p, before, "a refused regeneration is not a model write");
}

#[test]
fn forced_regeneration_discards_manual_edits_and_target_annotations() {
    let mut p = sample_project();
    p.fps = Some(Seconds::from_integer(30));
    p.add_annotation(
        1,
        AnnotationKind::Expectation {
            expect: Expectation::Cam {
                asset: Some(1),
                group: None,
                tolerance_frames: 0,
            },
        },
        Anchor::Timeline {
            start: ClipPoint {
                clip: 1,
                source: Seconds::from_integer(0),
            },
            end: ClipPoint {
                clip: 1,
                source: Seconds::from_integer(1),
            },
        },
        provenance(),
    )
    .expect("source expectation");
    let id = p.derive_sequence(1, "Copy", None, None).expect("derive");
    // A forced target carries an edit and a note of its own.
    p.sequence_mut(id)
        .unwrap()
        .timeline
        .video_track_mut()
        .unwrap()
        .segments
        .clear();
    p.sequence_mut(id).unwrap().manual_edits = 3;
    p.add_annotation(
        id,
        AnnotationKind::Note {
            text: "gone".into(),
        },
        Anchor::Source {
            source: SourceRef::Asset { id: 1 },
            time: Seconds::from_integer(0),
        },
        provenance(),
    )
    .expect("target note");

    let desc = p.regenerate_sequence(id, true).expect("forced");
    assert!(
        desc.contains("forced: 3 manual edit(s) discarded"),
        "{desc}"
    );
    let target = p.sequence(id).unwrap();
    assert_eq!(
        target.timeline,
        p.sequence(1).unwrap().timeline,
        "the source timeline replaced the edited one"
    );
    assert_eq!(target.manual_edits, 0, "force resets the counter");
    let kinds: Vec<&AnnotationKind> = p.annotations_for(id).map(|a| &a.kind).collect();
    assert_eq!(kinds.len(), 1);
    assert!(matches!(kinds[0], AnnotationKind::Expectation { .. }));
    p.validate().expect("valid");
}

#[test]
fn regeneration_clamps_the_target_playhead_and_refuses_bad_targets() {
    let mut p = sample_project(); // 5 s
    p.fps = Some(Seconds::from_integer(30));
    let id = p.derive_sequence(1, "Copy", None, None).expect("derive");
    p.sequence_mut(id).unwrap().playhead = Seconds::from_integer(100);
    p.regenerate_sequence(id, false).expect("regenerate");
    assert_eq!(
        p.sequence(id).unwrap().playhead,
        p.sequence(id).unwrap().last_frame(),
        "the preserved cursor is clamped into the new timeline"
    );

    // A root sequence has no source to regenerate from.
    assert!(matches!(
        p.regenerate_sequence(1, false),
        Err(ProjectError::SequenceNotDerived(1))
    ));
    // A derived sequence whose source disappeared names the missing id.
    p.sequence_mut(id).unwrap().origin = SequenceOrigin::Derived {
        from: 99,
        spec: serde_json::json!({ "kind": "copy" }),
    };
    assert!(matches!(
        p.regenerate_sequence(id, true),
        Err(ProjectError::SequenceNotFound(99))
    ));
    // A hand-edited spec is a typed refusal, not a panic.
    p.sequence_mut(id).unwrap().origin = SequenceOrigin::Derived {
        from: 1,
        spec: serde_json::json!({ "kind": "copy", "fps": "not-a-rate" }),
    };
    assert!(matches!(
        p.regenerate_sequence(id, true),
        Err(ProjectError::SequenceSpec(sequence, _)) if sequence == id
    ));
}

#[test]
fn a_hand_edited_derive_spec_is_a_typed_refusal_and_changes_nothing() {
    let mut p = sample_project();
    let id = p.derive_sequence(1, "Copy", None, None).expect("derive");
    for spec in [
        serde_json::json!("copy"),
        serde_json::json!({ "kind": "other" }),
        serde_json::json!({ "kind": "copy", "presett": "preview" }),
        serde_json::json!({ "kind": "copy", "fps": 30 }),
        serde_json::json!({ "kind": "copy", "preset": "ultra" }),
        serde_json::json!({ "kind": "copy", "video": { "width": "wide" } }),
    ] {
        p.sequence_mut(id).unwrap().origin = SequenceOrigin::Derived {
            from: 1,
            spec: spec.clone(),
        };
        let before = p.clone();
        let error = p
            .regenerate_sequence(id, false)
            .expect_err("the spec must be read");
        assert!(
            matches!(&error, ProjectError::SequenceSpec(sequence, _) if *sequence == id),
            "{spec}: {error}"
        );
        assert_eq!(p, before, "{spec} must not touch the project");
    }
}

#[test]
fn a_derived_sequence_copies_a_non_active_source_and_inherits_the_settings() {
    let mut p = sample_project();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    let second = p
        .add_sequence(
            "Second",
            Some(Seconds::from_integer(24)),
            Some(VideoSettings {
                width: 720,
                height: 1280,
            }),
        )
        .unwrap();
    p.select_sequence(second).unwrap();
    let source_timeline = p.sequence(1).unwrap().timeline.clone();
    let id = p.derive_sequence(1, "Copy", None, None).unwrap();
    let copy = p.sequence(id).unwrap();
    assert_eq!(
        copy.origin,
        SequenceOrigin::Derived {
            from: 1,
            spec: serde_json::json!({ "kind": "copy" }),
        }
    );
    assert_eq!(copy.fps, Some(Seconds::from_integer(30)));
    assert_eq!(
        copy.video,
        Some(VideoSettings {
            width: 320,
            height: 240
        })
    );
    assert_eq!(copy.timeline, source_timeline);
    assert_eq!(p.active_id(), second, "the active source is irrelevant");
}

#[test]
fn a_zero_canvas_is_refused_before_a_sequence_is_added() {
    let mut p = Project::new();
    p.video = Some(VideoSettings {
        width: 0,
        height: 720,
    });
    assert!(matches!(p.validate(), Err(ProjectError::ZeroCanvas(1))));

    let mut p = sample_project();
    assert!(matches!(
        p.derive_sequence(
            1,
            "Zero",
            None,
            Some(VideoSettings {
                width: 1280,
                height: 0
            })
        ),
        Err(ProjectError::ZeroCanvas(2))
    ));
    assert_eq!(p.sequences.len(), 1, "the refusal did not add a sequence");
}

#[test]
fn a_derived_sequence_must_name_an_existing_source() {
    let mut p = Project::new();
    p.sequence_mut(1).unwrap().origin = SequenceOrigin::Derived {
        from: 99,
        spec: serde_json::json!({ "kind": "copy" }),
    };
    assert!(matches!(
        p.validate(),
        Err(ProjectError::SequenceNotFound(99))
    ));
}

#[test]
fn an_added_sequence_without_a_rate_stays_unset() {
    let mut p = sample_project();
    p.fps = Some(Seconds::from_integer(30));
    let id = p.add_sequence("No rate", None, None).unwrap();
    let added = p.sequence(id).unwrap();
    assert!(
        added.fps.is_none(),
        "add stores the missing rate as None instead of inheriting the active sequence's"
    );
    assert_eq!(
        p.sequence(1).unwrap().fps,
        Some(Seconds::from_integer(30)),
        "the active sequence keeps its own rate"
    );
    // nle-ffmpeg's compile_export refuses this sequence with `NoFps` until a
    // clip or `sequence add --fps` supplies one; nle-core cannot depend on the
    // graph crate, so that refusal is not asserted here.
}

#[test]
fn an_added_sequence_without_a_canvas_stays_unset() {
    let mut p = sample_project();
    p.video = Some(VideoSettings {
        width: 1920,
        height: 1080,
    });
    let id = p
        .add_sequence("No canvas", Some(Seconds::from_integer(30)), None)
        .unwrap();
    assert!(
        p.sequence(id).unwrap().video.is_none(),
        "add stores the missing canvas as None instead of inheriting the active sequence's"
    );
    p.select_sequence(id).unwrap();
    assert!(
        p.video.is_none(),
        "the selected sequence still has no canvas to export"
    );
    // Export refuses it with `NoSize` until a clip or
    // `sequence add --width/--height` supplies one.
}

#[test]
fn sequences_keep_their_own_settings_and_timelines() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Gap(Gap {
        duration: Seconds::from_integer(2),
    })];
    let second = p
        .add_sequence(
            "Vertical",
            Some(Seconds::from_integer(24)),
            Some(VideoSettings {
                width: 1080,
                height: 1920,
            }),
        )
        .unwrap();
    assert_eq!(second, 2);
    p.select_sequence(second).unwrap();
    assert_eq!(p.active_id(), second);
    assert_eq!(p.fps, Some(Seconds::from_integer(24)));
    assert_eq!(
        p.video,
        Some(VideoSettings {
            width: 1080,
            height: 1920
        })
    );
    assert!(p.timeline.video_track().unwrap().segments.is_empty());
    p.select_sequence(1).unwrap();
    assert_eq!(p.fps, Some(Seconds::from_integer(30)));
    assert_eq!(p.timeline.video_track().unwrap().segments.len(), 1);
}

#[test]
fn select_sequence_refuses_an_unknown_id_and_keeps_the_active_one() {
    let mut p = Project::new();
    assert!(matches!(
        p.select_sequence(99),
        Err(ProjectError::SequenceNotFound(99))
    ));
    assert_eq!(p.active_id(), 1);
}

#[test]
fn a_sequence_counts_manual_edits_but_not_undo() {
    let mut p = sample_project();
    p.fps = Some(Seconds::from_integer(30));
    let before = p.active_sequence().manual_edits;
    let mut history = History::default();
    let batch = edit::split_on(&p, 0, 1.0).unwrap();
    history.apply(&mut p, batch, 0).unwrap();
    assert_eq!(p.active_sequence().manual_edits, before + 1);
    history.undo(&mut p).unwrap();
    assert_eq!(
        p.active_sequence().manual_edits,
        before + 1,
        "undo does not rewrite the manual-edit counter"
    );
}

#[test]
fn a_new_project_starts_at_revision_zero() {
    let p = Project::new();
    assert_eq!(p.revision, 0);
    let text = serde_json::to_string(&p).unwrap();
    let back: Project = serde_json::from_str(&text).unwrap();
    assert_eq!(back.revision, 0);
}

#[test]
fn setting_a_derived_sequences_preset_pins_its_origin_and_inherit_restores_it() {
    let mut p = sample_project();
    p.fps = Some(Seconds::from_integer(30));
    let source = p.active_id();
    p.sequence_mut(source).unwrap().export_preset = ExportPreset::Max;
    let copy = p
        .derive_sequence(source, "Copy", None, None)
        .expect("derive");
    assert_eq!(
        p.sequence(copy).unwrap().origin,
        SequenceOrigin::Derived {
            from: source,
            spec: serde_json::json!({ "kind": "copy" }),
        },
        "an inherited tier starts as absence"
    );

    // Pinning writes the origin spec as well as the live field, so a later
    // regeneration keeps it.
    assert!(p.set_export_preset(copy, ExportPreset::Preview).unwrap());
    assert_eq!(
        p.sequence(copy).unwrap().export_preset,
        ExportPreset::Preview
    );
    assert_eq!(
        p.sequence(copy).unwrap().origin,
        SequenceOrigin::Derived {
            from: source,
            spec: serde_json::json!({ "kind": "copy", "preset": "preview" }),
        }
    );
    p.sequence_mut(source).unwrap().export_preset = ExportPreset::Balanced;
    p.regenerate_sequence(copy, false).expect("regenerate");
    assert_eq!(
        p.sequence(copy).unwrap().export_preset,
        ExportPreset::Preview,
        "the pin survives a source-tier change"
    );

    // Inherit drops the key and restores the source's current tier; a repeat
    // is a no-op.
    assert!(p.inherit_export_preset(copy).unwrap());
    assert_eq!(
        p.sequence(copy).unwrap().export_preset,
        ExportPreset::Balanced
    );
    assert_eq!(
        p.sequence(copy).unwrap().origin,
        SequenceOrigin::Derived {
            from: source,
            spec: serde_json::json!({ "kind": "copy" }),
        }
    );
    assert!(!p.inherit_export_preset(copy).unwrap());
    p.sequence_mut(source).unwrap().export_preset = ExportPreset::Max;
    p.regenerate_sequence(copy, false).expect("regenerate");
    assert_eq!(
        p.sequence(copy).unwrap().export_preset,
        ExportPreset::Max,
        "after inherit the copy follows the source again"
    );
}

#[test]
fn pinning_the_inherited_tier_records_it_without_reporting_a_change() {
    let mut p = sample_project();
    p.fps = Some(Seconds::from_integer(30));
    let source = p.active_id();
    p.sequence_mut(source).unwrap().export_preset = ExportPreset::Max;
    let copy = p
        .derive_sequence(source, "Copy", None, None)
        .expect("derive");
    assert!(
        !p.set_export_preset(copy, ExportPreset::Max).unwrap(),
        "the live tier did not change"
    );
    assert_eq!(
        p.sequence(copy).unwrap().origin,
        SequenceOrigin::Derived {
            from: source,
            spec: serde_json::json!({ "kind": "copy", "preset": "max" }),
        },
        "but the same-value set pins it against a later source change"
    );
    p.sequence_mut(source).unwrap().export_preset = ExportPreset::Preview;
    p.regenerate_sequence(copy, false).expect("regenerate");
    assert_eq!(
        p.sequence(copy).unwrap().export_preset,
        ExportPreset::Max,
        "the pin now holds"
    );
}

#[test]
fn a_root_sequence_preset_stays_out_of_the_origin_and_cannot_inherit() {
    let mut p = sample_project();
    assert!(p.set_export_preset(1, ExportPreset::Max).unwrap());
    assert_eq!(p.active_sequence().origin, SequenceOrigin::Root);
    assert!(matches!(
        p.inherit_export_preset(1),
        Err(ProjectError::SequenceNotDerived(1))
    ));
    assert_eq!(
        p.active_sequence().export_preset,
        ExportPreset::Max,
        "a refused inherit leaves the root tier alone"
    );
}

#[test]
fn regeneration_can_write_or_clear_a_preset_pin_once() {
    let mut p = sample_project();
    p.fps = Some(Seconds::from_integer(30));
    let source = p.active_id();
    p.sequence_mut(source).unwrap().export_preset = ExportPreset::Max;
    // A legacy copy: derived without a `preset` key, so it inherits.
    let copy = p
        .derive_sequence(source, "Copy", None, None)
        .expect("derive");
    p.sequence_mut(source).unwrap().export_preset = ExportPreset::Preview;
    p.regenerate_sequence_with_preset(copy, false, Some(PresetChoice::Pin(ExportPreset::Max)))
        .expect("regenerate with a pin");
    assert_eq!(p.sequence(copy).unwrap().export_preset, ExportPreset::Max);
    assert_eq!(
        p.sequence(copy).unwrap().origin,
        SequenceOrigin::Derived {
            from: source,
            spec: serde_json::json!({ "kind": "copy", "preset": "max" }),
        },
        "the repair is recorded in the regenerated spec"
    );
    p.sequence_mut(source).unwrap().export_preset = ExportPreset::Balanced;
    p.regenerate_sequence(copy, false).expect("regenerate");
    assert_eq!(
        p.sequence(copy).unwrap().export_preset,
        ExportPreset::Max,
        "the one-time repair survives the next source change"
    );

    // `Inherit` clears the pin in the same write.
    p.regenerate_sequence_with_preset(copy, false, Some(PresetChoice::Inherit))
        .expect("regenerate with inherit");
    assert_eq!(
        p.sequence(copy).unwrap().export_preset,
        ExportPreset::Balanced
    );
    assert_eq!(
        p.sequence(copy).unwrap().origin,
        SequenceOrigin::Derived {
            from: source,
            spec: serde_json::json!({ "kind": "copy" }),
        }
    );
    p.sequence_mut(source).unwrap().export_preset = ExportPreset::Preview;
    p.regenerate_sequence(copy, false).expect("regenerate");
    assert_eq!(
        p.sequence(copy).unwrap().export_preset,
        ExportPreset::Preview,
        "the cleared pin follows the source again"
    );
}

#[test]
fn a_sequence_stores_an_explicit_export_preset() {
    let mut p = Project::new();
    let id = p
        .add_sequence_with_preset("Master", None, None, Some(ExportPreset::Max))
        .expect("add");
    assert_eq!(p.sequence(id).unwrap().export_preset, ExportPreset::Max);

    // A derive copies the source tier unless the caller overrides it.
    let copy = p.derive_sequence(id, "Copy", None, None).expect("derive");
    assert_eq!(p.sequence(copy).unwrap().export_preset, ExportPreset::Max);
    let preview = p
        .derive_sequence_with_preset(id, "Preview copy", None, None, Some(ExportPreset::Preview))
        .expect("derive with a tier");
    assert_eq!(
        p.sequence(preview).unwrap().export_preset,
        ExportPreset::Preview
    );

    // The setter is id-addressed, not active-sequence-addressed.
    assert!(p.set_export_preset(copy, ExportPreset::Balanced).unwrap());
    assert_eq!(
        p.sequence(copy).unwrap().export_preset,
        ExportPreset::Balanced
    );
    assert!(
        !p.set_export_preset(copy, ExportPreset::Balanced).unwrap(),
        "repeating the tier is a no-op"
    );
    assert!(matches!(
        p.set_export_preset(99, ExportPreset::Max),
        Err(ProjectError::SequenceNotFound(99))
    ));
}

#[test]
fn a_missing_export_preset_reads_as_balanced() {
    let p = sample_project();
    let mut value = serde_json::to_value(&p).expect("project json");
    for sequence in value["sequences"].as_array_mut().expect("sequences") {
        sequence
            .as_object_mut()
            .expect("sequence object")
            .remove("export_preset");
    }
    let back: Project = serde_json::from_value(value).expect("a v20 project without the field");
    assert_eq!(
        back.active_sequence().export_preset,
        ExportPreset::Balanced,
        "#[serde(default)] keeps an older hand-written sequence readable"
    );
}
