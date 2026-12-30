use super::*;

#[test]
fn save_clamps_a_clip_that_reads_past_its_media() {
    let mut doc = document();
    if let Segment::Clip(c) = &mut doc
        .project_mut()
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
    let loaded = Project::load(&path).unwrap();
    let seg = &loaded.timeline.video_track().unwrap().segments[0];
    assert!(
        seg.duration() <= Seconds::from_integer(4),
        "saved {} s of a 4 s asset",
        nle_core::time::format_seconds(&seg.duration())
    );
}

#[test]
fn save_clamps_a_rate_less_sequence() {
    // No frame rate means no frame grid, but every write path still clamps
    // clips to their media: `99` s on a 4 s asset must become 4, not be
    // written past EOF.
    let mut doc = document();
    doc.project_mut().fps = None;
    if let Segment::Clip(c) = &mut doc
        .project_mut()
        .timeline
        .video_track_mut()
        .unwrap()
        .segments[0]
    {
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
    doc.project_mut().playhead = Seconds::from_integer(99);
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
    doc.project_mut().fps = None;
    doc.project_mut().playhead = Seconds::from_integer(99);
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
        .project_mut()
        .add_sequence("Short", Some(Seconds::new(30, 1)), None)
        .unwrap();
    // Stale cursors on both inactive timelines: one with media, one empty
    // (whose only representable position is 0).
    doc.project_mut().sequence_mut(second).unwrap().playhead = Seconds::from_integer(99);
    doc.project_mut().sequence_mut(empty).unwrap().playhead = Seconds::from_integer(99);
    doc.select_sequence(1).unwrap();
    if let Segment::Clip(c) = &mut doc
        .project_mut()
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
        doc.project().playhead,
        doc.project().last_frame(),
        "the media sequence adopted the clamp"
    );
    doc.select_sequence(empty).unwrap();
    assert_eq!(
        doc.project().playhead,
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
            nle_core::time::format_seconds(&loaded.playhead),
            nle_core::time::format_seconds(&loaded.last_frame())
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
    doc.project_mut().sequence_mut(second).unwrap().playhead = Seconds::from_integer(-5);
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
    if let Segment::Clip(c) = &mut doc
        .project_mut()
        .timeline
        .video_track_mut()
        .unwrap()
        .segments[0]
    {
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
    doc.project_mut().playhead = Seconds::from_integer(99);
    let revision = doc.revision();
    let dir = tempfile::tempdir().unwrap();
    // The parent is missing, so `Project::save`'s temp file cannot be
    // created even though the clamped copy validates.
    let path = dir.path().join("missing").join("nle.json");
    doc.save(&path).expect_err("no directory to write into");
    assert_eq!(
        doc.project().playhead,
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
    if let Segment::Clip(c) = &mut doc
        .project_mut()
        .timeline
        .video_track_mut()
        .unwrap()
        .segments[0]
    {
        c.asset = 99;
    }
    doc.project_mut().playhead = Seconds::from_integer(99);
    let revision = doc.revision();
    let playhead = doc.project_mut().playhead;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    let err = doc
        .save(&path)
        .expect_err("an unpooled asset refuses the save");
    assert!(matches!(err, ProjectError::Asset(99, _)), "{err}");
    assert_eq!(
        doc.project_mut().playhead,
        playhead,
        "the cursor is not repaired"
    );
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
        link: None,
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
        nle_core::edit::Histories::sidecar_path(&path).exists(),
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
        Err(nle_core::project::ProjectError::NoSequences)
    ));

    let mut value = serde_json::to_value(Project::new()).unwrap();
    value["active"] = serde_json::json!(99);
    let missing_active: Project = serde_json::from_value(value).unwrap();
    let mut doc = Document::new(missing_active);
    assert!(matches!(
        doc.save(&path),
        Err(nle_core::project::ProjectError::SequenceNotFound(99))
    ));

    let mut empty = Project::new();
    empty.sequences.clear();
    let (mut doc, _) = Document::rebuild(empty);
    assert!(matches!(
        doc.save(&path),
        Err(nle_core::project::ProjectError::NoSequences)
    ));
}

#[test]
fn a_repairing_save_bumps_the_revision() {
    let mut doc = document();
    if let Segment::Clip(c) = &mut doc
        .project_mut()
        .timeline
        .video_track_mut()
        .unwrap()
        .segments[0]
    {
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
        link: None,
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
    let mut register = Some(Register::of(doc.project(), one_second_clip(asset)));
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
    let mut register = Some(Register::of_range(doc.project(), &[one_second_clip(asset)]));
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
    doc.project_mut().timeline.track_mut(0).unwrap().sync = false;
    let before = doc.revision();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");
    doc.save(&path).unwrap();
    assert!(doc.project_mut().timeline.track(0).unwrap().sync);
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
    let seq = doc.project_mut().active_id();
    doc.project_mut()
        .annotations
        .push(nle_core::annotation::Annotation {
            id: 1,
            sequence: seq,
            kind: nle_core::annotation::AnnotationKind::Note {
                text: String::new(),
            },
            anchor: nle_core::annotation::Anchor::Sequence {
                time: Seconds::from_integer(0),
            },
            provenance: nle_core::provenance::Provenance {
                actor: nle_core::provenance::Actor::Human,
                at: 0,
            },
            status: nle_core::annotation::AnnotationStatus::Open,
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
    let sidecar = nle_core::edit::Histories::sidecar_path(&path);
    assert!(sidecar.is_file());
    doc.reset_history(&path).expect("reset history");
    assert!(!sidecar.exists(), "reset_history removes the sidecar");
    assert_eq!(doc.depth(), 0, "re-baselined to an empty stack");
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
fn a_playhead_only_save_leaves_the_revision_alone() {
    let mut doc = document();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.set_playhead(1.0);
    doc.save(&path).unwrap();
    assert_eq!(doc.revision(), 0);
    assert_eq!(Project::load(&path).unwrap().revision, 0);
}

#[test]
fn save_survives_clamp_dropping_a_subframe_clip_between_gaps() {
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let (asset, _) = p
        .add_asset("/media/red.mp4".into(), probe("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        Segment::Clip(Clip::new(
            asset,
            asset,
            Seconds::from_integer(0),
            Seconds::new(1, 100),
        )),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
    ];
    let mut doc = Document::new(p);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path).unwrap();
    let loaded = Project::load(&path).unwrap();
    let segments = &loaded.timeline.video_track().unwrap().segments;
    assert_eq!(
        segments.len(),
        1,
        "the sub-frame clip dropped and gaps folded"
    );
    assert!(matches!(
        &segments[0],
        Segment::Gap(gap) if gap.duration == Seconds::from_integer(2)
    ));
}

#[test]
fn save_survives_clamp_snapping_a_clip_beside_a_transition() {
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let (asset, _) = p
        .add_asset("/media/red.mp4".into(), probe("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip {
            id: 1,
            asset,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::new(301, 100),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
        Segment::Transition(Transition {
            id: 2,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::FadeBlack,
            a: TransitionSource::Clip {
                asset,
                src_in: Seconds::new(301, 100),
                src_out: Seconds::new(401, 100),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Black,
        }),
    ];
    let mut doc = Document::new(p);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path).unwrap();
    let loaded = Project::load(&path).unwrap();
    let segments = &loaded.timeline.video_track().unwrap().segments;
    let (Segment::Clip(clip), Segment::Transition(tr)) = (&segments[0], &segments[1]) else {
        panic!("expected clip + transition: {segments:?}");
    };
    assert_eq!(clip.asset_out, Seconds::from_integer(3));
    assert!(matches!(
        &tr.a,
        TransitionSource::Clip { src_in, src_out, .. }
            if *src_in == Seconds::from_integer(3) && *src_out == Seconds::from_integer(4)
    ));
}

#[test]
fn save_survives_transition_dur_snap_beside_clip() {
    use nle_core::timeline::{Transition, TransitionKind, TransitionSource};
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let (asset, _) = p
        .add_asset("/media/red.mp4".into(), probe("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip::new(
            1,
            asset,
            Seconds::from_integer(0),
            Seconds::from_integer(1),
        )),
        Segment::Transition(Transition {
            id: 2,
            dur: Seconds::new(1, 50),
            kind: TransitionKind::FadeBlack,
            a: TransitionSource::Clip {
                asset,
                src_in: Seconds::from_integer(1),
                src_out: Seconds::new(51, 50),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Black,
        }),
    ];
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let mut doc = Document::new(p);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path).unwrap();
    let loaded = Project::load(&path).unwrap();
    assert!(loaded.invariants().is_ok(), "{:?}", loaded.invariants());
    let segments = &loaded.timeline.video_track().unwrap().segments;
    assert!(matches!(
        &segments[1],
        Segment::Transition(tr)
            if tr.dur == Seconds::new(1, 30)
                && matches!(&tr.a, TransitionSource::Clip { src_in, src_out, .. }
                    if *src_in == Seconds::from_integer(1)
                        && *src_out == Seconds::from_integer(1) + Seconds::new(1, 30))
    ));
}

#[test]
fn save_preserves_an_owned_full_fade_span_beside_a_snapped_clip() {
    use nle_core::timeline::{Transition, TransitionKind, TransitionSource};
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let (asset, _) = p
        .add_asset("/media/red.mp4".into(), probe("10"))
        .expect("asset");
    let fade = Transition {
        id: 3,
        dur: Seconds::from_integer(1),
        kind: TransitionKind::FadeBlack,
        a: TransitionSource::Clip {
            asset,
            src_in: Seconds::new(301, 100),
            src_out: Seconds::new(401, 100),
            effects: Vec::new(),
            owner: Some(2),
        },
        b: TransitionSource::Black,
    };
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip::new(
            1,
            asset,
            Seconds::from_integer(0),
            Seconds::new(301, 100),
        )),
        Segment::Transition(fade.clone()),
    ];
    let mut doc = Document::new(p);
    let note = doc
        .add_annotation(
            nle_core::annotation::AnnotationKind::Marker { text: None },
            Anchor::Timeline {
                start: ClipPoint {
                    clip: 2,
                    source: Seconds::new(801, 200),
                },
                end: ClipPoint {
                    clip: 2,
                    source: Seconds::new(801, 200),
                },
            },
            0,
        )
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path).unwrap();
    let loaded = Project::load(&path).unwrap();
    assert!(loaded.invariants().is_ok(), "{:?}", loaded.invariants());
    let segments = &loaded.timeline.video_track().unwrap().segments;
    let (Segment::Clip(clip), Segment::Transition(tr)) = (&segments[0], &segments[1]) else {
        panic!("expected clip + owned fade: {segments:?}");
    };
    assert_eq!(
        clip.asset_out,
        Seconds::from_integer(3),
        "neighbour snapped"
    );
    assert_eq!(
        tr, &fade,
        "the owned span kept its source window across save/load"
    );
    let annotation = loaded.annotation(note).expect("annotation survived");
    assert_eq!(
        loaded.annotation_span(annotation),
        Some((Seconds::new(799, 200), Seconds::new(799, 200))),
        "the consumed clip's annotation still resolves through its owner"
    );
}

#[test]
fn save_survives_snapped_clip_across_gap_beside_transition() {
    use nle_core::timeline::{Transition, TransitionKind, TransitionSource};
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let (asset, _) = p
        .add_asset("/media/red.mp4".into(), probe("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip::new(
            1,
            asset,
            Seconds::from_integer(0),
            Seconds::new(101, 100),
        )),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        Segment::Transition(Transition {
            id: 2,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Clip {
                asset,
                src_in: Seconds::new(101, 100),
                src_out: Seconds::new(201, 100),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Clip {
                asset,
                src_in: Seconds::new(201, 100),
                src_out: Seconds::new(301, 100),
                effects: Vec::new(),
                owner: None,
            },
        }),
        Segment::Clip(Clip::new(
            3,
            asset,
            Seconds::new(301, 100),
            Seconds::new(401, 100),
        )),
    ];
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let mut doc = Document::new(p);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path).unwrap();
    let loaded = Project::load(&path).unwrap();
    assert!(loaded.invariants().is_ok(), "{:?}", loaded.invariants());
    let segments = &loaded.timeline.video_track().unwrap().segments;
    assert!(matches!(
        &segments[2],
        Segment::Transition(tr)
            if matches!(&tr.a, TransitionSource::Clip { src_in, src_out, .. }
                if *src_in == Seconds::from_integer(1) && *src_out == Seconds::from_integer(2))
    ));

#[test]
fn reset_history_propagates_a_sidecar_removal_failure() {
    let mut doc = document();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");
    doc.save(&path).unwrap();
    doc.edit(&Action::Split { track: 0, at: 1.0 }, 0.0, &mut None)
        .unwrap();
    doc.save_history(&path).unwrap();
    assert_eq!(doc.depth(), 1);
    let sidecar = nle_core::edit::Histories::sidecar_path(&path);
    std::fs::remove_file(&sidecar).unwrap();
    std::fs::create_dir_all(&sidecar).unwrap();
    let err = doc
        .reset_history(&path)
        .expect_err("directory blocks removal");
    assert!(
        err.kind() == std::io::ErrorKind::IsADirectory || err.raw_os_error().is_some(),
        "{err}"
    );
    assert_eq!(doc.depth(), 1, "a failed reset leaves the stacks untouched");
}

#[test]
fn reset_history_removes_current_sidecar_atomically_on_legacy_failure() {
    let mut doc = document();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");
    doc.save(&path).unwrap();
    doc.edit(&Action::Split { track: 0, at: 1.0 }, 0.0, &mut None)
        .unwrap();
    doc.save_history(&path).unwrap();
    let current = nle_core::edit::Histories::sidecar_path(&path);
    let before = std::fs::read(&current).unwrap();
    let legacy = super::state::legacy_history_path(&path);
    std::fs::create_dir_all(&legacy).unwrap();
    let err = doc
        .reset_history(&path)
        .expect_err("legacy directory blocks reset");
    assert!(
        err.kind() == std::io::ErrorKind::IsADirectory || err.raw_os_error().is_some(),
        "{err}"
    );
    assert_eq!(
        std::fs::read(&current).unwrap(),
        before,
        "the current sidecar is untouched when a legacy path fails"
    );
    assert_eq!(doc.depth(), 1, "the stacks stay untouched");
}

#[cfg(unix)]
#[test]
fn reset_history_reports_unreadable_sidecar() {
    use std::os::unix::fs::PermissionsExt;

    let mut doc = document();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");
    doc.save(&path).unwrap();
    doc.edit(&Action::Split { track: 0, at: 1.0 }, 0.0, &mut None)
        .unwrap();
    doc.save_history(&path).unwrap();
    let sidecar = nle_core::edit::Histories::sidecar_path(&path);
    let before = std::fs::read(&sidecar).unwrap();
    std::fs::set_permissions(&sidecar, std::fs::Permissions::from_mode(0o000)).unwrap();

    let error = doc
        .reset_history(&path)
        .expect_err("an unreadable sidecar aborts the reset");
    std::fs::set_permissions(&sidecar, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(
        error.kind(),
        std::io::ErrorKind::PermissionDenied,
        "{error}"
    );
    assert_eq!(doc.depth(), 1, "the stacks stay untouched");
    assert_eq!(
        std::fs::read(&sidecar).unwrap(),
        before,
        "the unreadable sidecar was not unlinked or overwritten"
    );
}

#[cfg(unix)]
#[test]
fn reset_history_rollback_keeps_sidecar_private() {
    use std::os::unix::fs::PermissionsExt;

    let mut doc = document();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");
    doc.save(&path).unwrap();
    doc.edit(&Action::Split { track: 0, at: 1.0 }, 0.0, &mut None)
        .unwrap();
    doc.save_history(&path).unwrap();
    let current = nle_core::edit::Histories::sidecar_path(&path);
    let current_bytes = std::fs::read(&current).unwrap();

    // Removal runs legacy-stem, legacy-adjacent, current. A legacy-stem file
    // is removed first; making the project directory read-only then makes the
    // legacy-adjacent removal fail, forcing rollback of the first removal.
    let legacy_stem = super::state::legacy_stem_history_path(&path);
    std::fs::create_dir_all(legacy_stem.parent().unwrap()).unwrap();
    let legacy_stem_bytes = b"{\"version\":40,\"stacks\":{}}\n";
    std::fs::write(&legacy_stem, legacy_stem_bytes).unwrap();
    std::fs::set_permissions(&legacy_stem, std::fs::Permissions::from_mode(0o644)).unwrap();
    let legacy = super::state::legacy_history_path(&path);
    std::fs::write(&legacy, b"old").unwrap();
    let original_dir_perms = std::fs::metadata(dir.path()).unwrap().permissions();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555)).unwrap();

    let error = doc
        .reset_history(&path)
        .expect_err("the read-only project directory blocks legacy removal");
    std::fs::set_permissions(dir.path(), original_dir_perms).unwrap();

    assert_eq!(
        error.kind(),
        std::io::ErrorKind::PermissionDenied,
        "{error}"
    );
    assert_eq!(doc.depth(), 1, "the stacks stay untouched");
    assert_eq!(
        std::fs::read(&legacy_stem).unwrap(),
        legacy_stem_bytes,
        "the first removal was rolled back"
    );
    let mode = std::fs::metadata(&legacy_stem)
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600, "the restored sidecar is owner-only");
    assert!(legacy.exists(), "the failing path was not removed");
    assert_eq!(
        std::fs::read(&current).unwrap(),
        current_bytes,
        "the current sidecar was not touched"
    );
}
