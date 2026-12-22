use super::*;
use crate::annotation::{Anchor, ClipPoint};

#[test]
fn save_clamps_a_clip_that_reads_past_its_media() {
    let mut doc = document();
    if let Segment::Clip(c) = &mut doc.project.timeline.video_track_mut().unwrap().segments[0] {
        c.asset_out = Seconds::from_integer(9);
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path).unwrap();
    let loaded = Project::load(&path).unwrap();
    let seg = &loaded.timeline.video_track().unwrap().segments[0];
    assert!(
        seg.duration() <= Seconds::from_integer(4),
        "saved {} s of a 4 s asset",
        crate::time::format_seconds(&seg.duration())
    );
}

#[test]
fn save_clamps_a_rate_less_sequence() {
    // No frame rate means no frame grid, but every write path still clamps
    // clips to their media: `99` s on a 4 s asset must become 4, not be
    // written past EOF.
    let mut doc = document();
    doc.project.fps = None;
    if let Segment::Clip(c) = &mut doc.project.timeline.video_track_mut().unwrap().segments[0] {
        c.asset_out = Seconds::from_integer(99);
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path).unwrap();
    let loaded = Project::load(&path).unwrap();
    let seg = &loaded.timeline.video_track().unwrap().segments[0];
    assert_eq!(
        seg.duration(),
        Seconds::from_integer(4),
        "a rate-less save clamped the source out-point to the media"
    );
}

#[test]
fn save_clamps_a_playhead_past_the_end() {
    let mut doc = document();
    // A front-end that forgot to write the cursor back can leave it past
    // the end; the file must never hold one, or the next session opens
    // outside the timeline.
    doc.project.playhead = Seconds::from_integer(99);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path).unwrap();
    let loaded = Project::load(&path).unwrap();
    assert_eq!(loaded.playhead, loaded.last_frame(), "clamped to the end");
    assert!(
        loaded.playhead < loaded.timeline.end(),
        "never `end` itself"
    );
}

#[test]
fn save_clamps_a_rate_less_playhead_before_the_end() {
    // An audio-only save has no frame grid; the cursor must still stay inside
    // `[0, end)`, not land on the exclusive end.
    let mut doc = document();
    doc.project.fps = None;
    doc.project.playhead = Seconds::from_integer(99);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path).unwrap();
    let loaded = Project::load(&path).unwrap();
    assert_eq!(loaded.playhead, loaded.last_frame());
    assert!(
        loaded.playhead < loaded.timeline.end(),
        "a rate-less cursor never sits on `end`"
    );
}

#[test]
fn save_clamps_sequences_that_are_not_active() {
    let mut doc = document();
    let second = second_sequence(&mut doc);
    let empty = doc
        .project
        .add_sequence("Short", Some(Seconds::new(30, 1)), None)
        .unwrap();
    // Stale cursors on both inactive timelines: one with media, one empty
    // (whose only representable position is 0).
    doc.project.sequence_mut(second).unwrap().playhead = Seconds::from_integer(99);
    doc.project.sequence_mut(empty).unwrap().playhead = Seconds::from_integer(99);
    doc.select_sequence(1).unwrap();
    if let Segment::Clip(c) = &mut doc
        .project
        .sequence_mut(second)
        .unwrap()
        .timeline
        .video_track_mut()
        .unwrap()
        .segments[0]
    {
        c.asset_out = Seconds::from_integer(9);
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path).unwrap();
    // Adoption happens in memory too, not only in the reloaded file.
    doc.select_sequence(second).unwrap();
    assert_eq!(
        doc.project.playhead,
        doc.project.last_frame(),
        "the media sequence adopted the clamp"
    );
    doc.select_sequence(empty).unwrap();
    assert_eq!(
        doc.project.playhead,
        Seconds::from_integer(0),
        "the empty sequence adopted 0"
    );
    doc.select_sequence(1).unwrap();
    let mut loaded = Project::load(&path).unwrap();
    let seg = &loaded
        .sequence(second)
        .unwrap()
        .timeline
        .video_track()
        .unwrap()
        .segments[0];
    assert!(
        seg.duration() <= Seconds::from_integer(4),
        "clamped to media"
    );
    assert_eq!(loaded.active_id(), 1, "saving kept the active sequence");
    let ids: Vec<u32> = loaded.sequences.iter().map(|s| s.id).collect();
    for id in ids {
        loaded.select_sequence(id).unwrap();
        assert!(
            loaded.playhead <= loaded.last_frame(),
            "sequence {id}: playhead {} past last frame {}",
            crate::time::format_seconds(&loaded.playhead),
            crate::time::format_seconds(&loaded.last_frame())
        );
    }
    loaded.select_sequence(empty).unwrap();
    assert_eq!(
        loaded.playhead,
        Seconds::from_integer(0),
        "an empty sequence clamps its cursor to 0"
    );
}

#[test]
fn save_clamps_a_negative_playhead_to_zero() {
    let mut doc = document();
    let second = second_sequence(&mut doc);
    // A negative rational writes as "-5/1", which `parse_rate` refuses, so
    // an unclamped save would leave a file that no longer loads.
    doc.project.sequence_mut(second).unwrap().playhead = Seconds::from_integer(-5);
    doc.select_sequence(1).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path).unwrap();
    let mut loaded = Project::load(&path).unwrap();
    loaded.select_sequence(second).unwrap();
    assert_eq!(
        loaded.playhead,
        Seconds::from_integer(0),
        "a negative cursor clamps to the first frame"
    );
}

#[test]
fn a_refused_save_leaves_an_existing_file_unchanged() {
    let mut doc = document();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path).unwrap();
    let valid = std::fs::read(&path).unwrap();
    // An unpooled asset makes the model invalid after a valid write.
    if let Segment::Clip(c) = &mut doc.project.timeline.video_track_mut().unwrap().segments[0] {
        c.asset = 99;
    }
    doc.save(&path)
        .expect_err("an unpooled asset refuses the save");
    assert_eq!(
        std::fs::read(&path).unwrap(),
        valid,
        "a refusal never rewrites the previous valid file"
    );
}

#[test]
fn a_failed_persist_keeps_the_stale_cursor_in_memory() {
    let mut doc = document();
    doc.project.playhead = Seconds::from_integer(99);
    let revision = doc.revision();
    let dir = tempfile::tempdir().unwrap();
    // The parent is missing, so `Project::save`'s temp file cannot be
    // created even though the clamped copy validates.
    let path = dir.path().join("missing").join("nle.json");
    doc.save(&path).expect_err("no directory to write into");
    assert_eq!(
        doc.project.playhead,
        Seconds::from_integer(99),
        "the repaired copy was not adopted"
    );
    assert_eq!(
        doc.revision(),
        revision,
        "a failed persist is not a model write"
    );
    assert!(!path.exists());
}

#[test]
fn a_refused_save_leaves_the_document_unchanged() {
    let mut doc = document();
    // An unpooled asset makes the model invalid, and the stale cursor is
    // what save would otherwise repair before the refusal.
    if let Segment::Clip(c) = &mut doc.project.timeline.video_track_mut().unwrap().segments[0] {
        c.asset = 99;
    }
    doc.project.playhead = Seconds::from_integer(99);
    let revision = doc.revision();
    let playhead = doc.project.playhead;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    let err = doc
        .save(&path)
        .expect_err("an unpooled asset refuses the save");
    assert!(matches!(err, ProjectError::Asset(99, _)), "{err}");
    assert_eq!(doc.project.playhead, playhead, "the cursor is not repaired");
    assert_eq!(
        doc.revision(),
        revision,
        "a refused save is not a model write"
    );
    assert!(!path.exists(), "nothing reached disk");
}

#[test]
fn rebuild_clamps_and_drops_the_old_stack() {
    let mut doc = document();
    let batch = edit::split_on(&doc, 0, 1.0).unwrap();
    doc.apply(batch, 0).unwrap();
    assert!(doc.can_undo());

    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let (asset, _) = p
        .add_asset("/media/red.mp4".into(), probe("4"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 7,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(9),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    })];
    let (doc, notes) = Document::rebuild(p);
    assert_eq!(doc.depth(), 0);
    assert_eq!(doc.revision(), 1, "a rebuild is one model revision");
    assert!(!notes.is_empty(), "the clamp reported the adjustment");
    let seg = &doc.timeline.video_track().unwrap().segments[0];
    assert!(seg.duration() <= Seconds::from_integer(4));
}

#[test]
fn save_history_takes_the_project_path_and_leaves_the_project_file() {
    let mut doc = document();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");
    doc.save(&path).unwrap();
    doc.save_history(&path).unwrap();
    assert!(
        Project::load(&path).is_ok(),
        "the project file stays a project"
    );
    assert!(
        crate::edit::Histories::sidecar_path(&path).exists(),
        "the sidecar lands in the project state directory"
    );
}

#[test]
fn save_refuses_an_empty_project_instead_of_panicking() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");

    let mut empty = Project::new();
    empty.sequences.clear();
    let mut doc = Document::new(empty);
    assert!(matches!(
        doc.save(&path),
        Err(crate::project::ProjectError::NoSequences)
    ));

    let mut value = serde_json::to_value(Project::new()).unwrap();
    value["active"] = serde_json::json!(99);
    let missing_active: Project = serde_json::from_value(value).unwrap();
    let mut doc = Document::new(missing_active);
    assert!(matches!(
        doc.save(&path),
        Err(crate::project::ProjectError::SequenceNotFound(99))
    ));

    let mut empty = Project::new();
    empty.sequences.clear();
    let (mut doc, _) = Document::rebuild(empty);
    assert!(matches!(
        doc.save(&path),
        Err(crate::project::ProjectError::NoSequences)
    ));
}

#[test]
fn a_repairing_save_bumps_the_revision() {
    let mut doc = document();
    if let Segment::Clip(c) = &mut doc.project.timeline.video_track_mut().unwrap().segments[0] {
        c.asset_out = Seconds::from_integer(9);
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");
    let before = doc.revision();
    doc.save(&path).unwrap();
    assert_eq!(doc.revision(), before + 1, "the clamp changed the model");
    assert_eq!(Project::load(&path).unwrap().revision, before + 1);
}

#[test]
fn a_rebuild_bumps_the_revision_once() {
    let (doc, _) = Document::rebuild(Project::new());
    assert_eq!(doc.revision(), 1);
}

/// A rate-less document with one pooled 30000/1001 video asset.
fn rate_less_document() -> (Document, u32) {
    let mut p = Project::new();
    let mut probe = probe("10");
    probe.streams[0].r_frame_rate = Some("30000/1001".into());
    let (asset, _) = p
        .add_asset("/media/pooled.mp4".into(), probe)
        .expect("asset");
    (Document::new(p), asset)
}

/// A one-second clipboard/pool clip for `asset`.
fn one_second_clip(asset: u32) -> Segment {
    Segment::Clip(Clip {
        id: 0,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(1),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    })
}

/// `1 s` at `30000/1001` is 30 frames (1.001 s), so the adopted grid changes
/// the clip. The paste must record that clamped clip in history; if the rate
/// is adopted only afterwards, `save` re-clamps outside the stack and undo
/// refuses. Covers the pool-insert shape (an explicit segment).
#[test]
fn a_pasted_clip_undoes_after_save_on_an_adopted_grid() {
    let (mut doc, asset) = rate_less_document();
    let mut register = None;
    doc.edit(
        &Action::Paste {
            track: 0,
            at: 0.0,
            ripple: true,
            segment: Some(one_second_clip(asset)),
        },
        0.0,
        &mut register,
    )
    .unwrap();
    assert_eq!(doc.fps, Some(Seconds::new(30000, 1001)));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");
    doc.save(&path).unwrap();
    doc.undo().unwrap();
    assert!(doc.timeline.video_track().unwrap().segments.is_empty());
}

/// The same invariant through the yank register (`segment: None`), the path
/// `:paste` and the TUI take.
#[test]
fn a_register_paste_undoes_after_save_on_an_adopted_grid() {
    let (mut doc, asset) = rate_less_document();
    let mut register = Some(Register::of(&doc.project, one_second_clip(asset)));
    doc.edit(
        &Action::Paste {
            track: 0,
            at: 0.0,
            ripple: true,
            segment: None,
        },
        0.0,
        &mut register,
    )
    .unwrap();
    assert_eq!(doc.fps, Some(Seconds::new(30000, 1001)));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");
    doc.save(&path).unwrap();
    doc.undo().unwrap();
    assert!(doc.timeline.video_track().unwrap().segments.is_empty());
}

/// And through the visual range paste, which plans with `insert_segments_on`.
#[test]
fn a_range_paste_undoes_after_save_on_an_adopted_grid() {
    let (mut doc, asset) = rate_less_document();
    let mut register = Some(Register::of_range(&doc.project, &[one_second_clip(asset)]));
    doc.edit(
        &Action::PasteRange { track: 0, at: 0.0 },
        0.0,
        &mut register,
    )
    .unwrap();
    assert_eq!(doc.fps, Some(Seconds::new(30000, 1001)));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");
    doc.save(&path).unwrap();
    doc.undo().unwrap();
    assert!(doc.timeline.video_track().unwrap().segments.is_empty());
}

#[test]
fn a_base_sync_repair_is_a_model_write_and_bumps_the_revision() {
    let mut doc = document();
    doc.project.timeline.track_mut(0).unwrap().sync = false;
    let before = doc.revision();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");
    doc.save(&path).unwrap();
    assert!(doc.project.timeline.track(0).unwrap().sync);
    assert_eq!(doc.revision(), before + 1, "the clamp repaired the model");
    assert!(
        Project::load(&path)
            .unwrap()
            .timeline
            .track(0)
            .unwrap()
            .sync
    );
}

#[test]
fn save_refuses_an_invalid_annotation_and_writes_nothing() {
    let mut doc = document();
    let seq = doc.project.active_id();
    doc.project.annotations.push(crate::annotation::Annotation {
        id: 1,
        sequence: seq,
        kind: crate::annotation::AnnotationKind::Note {
            text: String::new(),
        },
        anchor: crate::annotation::Anchor::Sequence {
            time: Seconds::from_integer(0),
        },
        provenance: crate::provenance::Provenance {
            actor: crate::provenance::Actor::Human,
            at: 0,
        },
        status: crate::annotation::AnnotationStatus::Open,
    });
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");
    let err = doc.save(&path).unwrap_err();
    assert!(matches!(err, ProjectError::Annotation(1, _)), "{err}");
    assert!(!path.exists(), "a refused save writes nothing");
}

#[test]
fn reset_history_drops_persisted_stacks_and_sidecar() {
    let mut doc = document();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");
    doc.save(&path).unwrap();
    doc.edit(&Action::Split { track: 0, at: 1.0 }, 0.0, &mut None)
        .unwrap();
    assert_eq!(doc.depth(), 1);
    doc.save_history(&path).unwrap();
    let sidecar = crate::edit::Histories::sidecar_path(&path);
    assert!(sidecar.is_file());
    doc.reset_history(&path);
    assert!(!sidecar.exists(), "reset_history removes the sidecar");
    assert_eq!(doc.depth(), 0, "re-baselined to an empty stack");
}

#[test]
fn save_never_stores_end_at_the_extreme_supported_fps() {
    let mut p = Project::new();
    p.fps = Some(Seconds::new(i64::MAX, 86400));
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Gap(crate::timeline::Gap {
        duration: Seconds::from_integer(5),
    })];
    p.playhead = Seconds::from_integer(99);
    let mut doc = Document::new(p);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path).unwrap();
    let loaded = Project::load(&path).unwrap();
    assert!(loaded.last_frame() < loaded.timeline.end());
    assert!(loaded.playhead <= loaded.last_frame());
    assert!(loaded.playhead < loaded.timeline.end());
}

/// A dropped paste on a rate-less sequence restores the format it adopted
/// (no fps/video/nhistory mutation when the outcome is unchanged).
#[test]
fn a_dropped_paste_on_a_rate_less_sequence_restores_the_adopted_format() {
    let mut p = Project::new();
    let mut probe = probe("10");
    probe.streams[0].r_frame_rate = Some("30000/1001".into());
    let (asset, _) = p.add_asset("/media/pooled.mp4".into(), probe).unwrap();
    let mut doc = Document::new(p);
    let revision = doc.revision();
    let mut register = None;
    let invalid = Segment::Clip(Clip {
        id: 0,
        asset,
        asset_in: Seconds::from_integer(3),
        asset_out: Seconds::from_integer(1),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    });
    let out = doc
        .edit(
            &Action::Paste {
                track: 0,
                at: 0.0,
                ripple: true,
                segment: Some(invalid),
            },
            0.0,
            &mut register,
        )
        .unwrap();
    assert!(!out.changed);
    assert_eq!(doc.fps, None);
    assert_eq!(doc.video, None);
    assert_eq!(doc.revision(), revision);
    assert_eq!(doc.depth(), 0);
    assert!(doc.timeline.video_track().unwrap().segments.is_empty());
}

/// Pasted clip undone and saved: the pre-existing off-grid clip was clamped
/// in the recorded before state, so redo after save still matches.
#[test]
fn a_pasted_clip_undoes_after_save_with_an_existing_off_grid_clip() {
    let mut p = Project::new();
    let (audio_asset, _) = p
        .add_asset(
            "/media/a.wav".into(),
            crate::testing::Probe::new()
                .duration("1")
                .audio_only()
                .build(),
        )
        .unwrap();
    let mut probe = probe("10");
    probe.streams[0].r_frame_rate = Some("30000/1001".into());
    let (video_asset, _) = p.add_asset("/media/v.mp4".into(), probe).unwrap();
    let audio_track = p.timeline.add_track(crate::timeline::TrackKind::Audio);
    p.timeline.tracks[audio_track].segments = vec![Segment::Clip(Clip {
        id: 10,
        asset: audio_asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(1),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    })];
    let mut doc = Document::new(p);
    let mut register = None;
    doc.edit(
        &Action::Paste {
            track: 0,
            at: 0.0,
            ripple: true,
            segment: Some(Segment::Clip(Clip {
                id: 0,
                asset: video_asset,
                asset_in: Seconds::from_integer(0),
                asset_out: Seconds::from_integer(1),
                speed: Seconds::from_integer(1),
                effects: Vec::new(),
            })),
        },
        0.0,
        &mut register,
    )
    .unwrap();
    doc.undo().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path).unwrap();
    doc.redo().expect("redo still matches after save");
}

/// `set_sequence` snapping an existing clip and updating the recorded
/// snapshots keeps prior history undoable after save.
#[test]
fn set_sequence_adoption_keeps_prior_history_undoable_after_save() {
    let mut p = Project::new();
    let (asset, _) = p
        .add_asset(
            "/media/a.wav".into(),
            crate::testing::Probe::new()
                .duration("1")
                .audio_only()
                .build(),
        )
        .unwrap();
    let audio = p.timeline.add_track(crate::timeline::TrackKind::Audio);
    let mut history = crate::edit::History::default();
    let mut register = None;
    crate::action::run_action(
        &mut p,
        &mut history,
        &mut register,
        &Action::Paste {
            track: audio,
            at: 0.0,
            ripple: true,
            segment: Some(Segment::Clip(Clip {
                id: 0,
                asset,
                asset_in: Seconds::from_integer(0),
                asset_out: Seconds::from_integer(1),
                speed: Seconds::from_integer(1),
                effects: Vec::new(),
            })),
        },
        0.0,
    )
    .unwrap();
    let mut doc = Document::with_history(p, history);
    doc.set_sequence(
        Some(Seconds::new(30000, 1001)),
        Some(crate::project::VideoSettings {
            width: 320,
            height: 240,
        }),
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path).unwrap();
    doc.undo()
        .expect("prior history still undoes after adoption+save");
    assert!(doc.timeline.tracks[audio].segments.is_empty());
}

#[test]
fn adoption_rescales_recorded_playhead_frames() {
    let mut p = Project::new();
    let (asset, _) = p
        .add_asset(
            "/media/a.wav".into(),
            crate::testing::Probe::new()
                .duration("3")
                .audio_only()
                .build(),
        )
        .unwrap();
    let audio = p.timeline.add_track(crate::timeline::TrackKind::Audio);
    let mut history = crate::edit::History::default();
    let mut register = None;
    crate::action::run_action(
        &mut p,
        &mut history,
        &mut register,
        &Action::Paste {
            track: audio,
            at: 0.0,
            ripple: true,
            segment: Some(Segment::Clip(Clip {
                id: 0,
                asset,
                asset_in: Seconds::from_integer(0),
                asset_out: Seconds::from_integer(1),
                speed: Seconds::from_integer(1),
                effects: Vec::new(),
            })),
        },
        2.0,
    )
    .unwrap();
    let mut doc = Document::with_history(p, history);
    let fps = Seconds::new(30000, 1001);
    doc.set_sequence(Some(fps), None);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path).unwrap();
    let undone = doc.undo().expect("undo prior entry after adoption");
    assert_eq!(
        undone.playhead,
        crate::time::frame_of(Some(&fps), 2.0),
        "the recorded frame is rescaled to the adopted grid"
    );
}

#[test]
fn format_adoption_reanchors_or_drops_timeline_annotations() {
    let mut p = Project::new();
    let mut probe = probe("1");
    probe.streams[0].r_frame_rate = Some("30000/1001".into());
    let (asset, _) = p.add_asset("/media/clip.mp4".into(), probe).unwrap();
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 7,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(1),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    })];
    let mut doc = Document::new(p);
    let id = doc
        .add_annotation(
            crate::annotation::AnnotationKind::Note { text: "pin".into() },
            Anchor::Timeline {
                start: ClipPoint {
                    clip: 7,
                    source: Seconds::new(99, 100),
                },
                end: ClipPoint {
                    clip: 7,
                    source: Seconds::new(99, 100),
                },
            },
            0,
        )
        .unwrap();
    doc.set_sequence(Some(Seconds::new(30000, 1001)), None);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path)
        .expect("adopted clip clamp dropped invalid note");
    assert!(doc.project.annotation(id).is_none());
}

#[test]
fn prior_history_annotation_survives_adoption_undo_after_save() {
    let mut p = Project::new();
    let mut probe = probe("1");
    probe.streams[0].r_frame_rate = Some("30000/1001".into());
    let (asset, _) = p.add_asset("/media/clip.mp4".into(), probe).unwrap();
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 7,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(1),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    })];
    let mut doc = Document::new(p);
    let id = doc
        .add_annotation(
            crate::annotation::AnnotationKind::Note { text: "pin".into() },
            Anchor::Timeline {
                start: ClipPoint {
                    clip: 7,
                    source: Seconds::new(1, 2),
                },
                end: ClipPoint {
                    clip: 7,
                    source: Seconds::new(1, 2),
                },
            },
            0,
        )
        .unwrap();
    doc.set_sequence(Some(Seconds::new(30000, 1001)), None);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path).unwrap();
    doc.undo()
        .expect("prior annotation entry still undoes after adoption and save");
    assert!(doc.project.annotation(id).is_none());
    let _ = id;
}
