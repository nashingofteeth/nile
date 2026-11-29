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
    assert_eq!(PROJECT_VERSION, 20);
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
