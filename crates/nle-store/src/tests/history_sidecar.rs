//! The sidecar: paths, versioning, and round-trips across a reload.

use std::path::PathBuf;

use super::*;

const SEQ: u32 = 1;

fn save(history: &History, path: &Path) {
    Histories::from_history(SEQ, history.clone())
        .save(path)
        .unwrap();
}

fn load(path: &Path) -> History {
    <Histories as HistoriesStore>::load(path)
        .unwrap()
        .get(SEQ)
        .expect("sequence stack")
        .clone()
}

#[test]
fn sidecar_path_maps_beside_the_project() {
    // The directory is `project-<file name>`: `p.json`/`p.bak` must differ.
    assert_eq!(
        Histories::sidecar_path(Path::new("nile.json")),
        PathBuf::from(".nile/project-nile.json/history.json")
    );
    // A project without an extension still gets a state directory.
    assert_eq!(
        Histories::sidecar_path(Path::new("dir/proj")),
        PathBuf::from("dir/.nile/project-proj/history.json")
    );
}

#[test]
fn an_old_adjacent_history_is_copied_into_the_state_directory() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("nile.json");
    let legacy = dir.path().join("nile.history.json");
    save(&History::default(), &legacy);
    let loaded = Histories::load_project(&project).unwrap();
    assert_eq!(loaded.get(SEQ).unwrap().depth(), 0);
    assert!(
        Histories::sidecar_path(&project).exists(),
        "the legacy sidecar is copied into .nile/<project-id>/"
    );
    assert!(legacy.exists(), "the old file is left for safety");
}

#[test]
fn a_legacy_sidecar_is_best_effort_and_shared_by_same_stem_projects() {
    let dir = tempfile::tempdir().unwrap();
    let json = dir.path().join("a.json");
    let bak = dir.path().join("a.bak");
    std::fs::write(&json, "{}").unwrap();
    std::fs::write(&bak, "{}").unwrap();
    // `<stem>.history.json` is the old adjacent spelling: both projects see
    // the same source because the stem is shared.
    let legacy = dir.path().join("a.history.json");
    save(&History::default(), &legacy);

    for project in [&json, &bak] {
        let loaded = Histories::load_project(project).unwrap();
        assert_eq!(loaded.get(SEQ).unwrap().depth(), 0);
        assert!(
            Histories::sidecar_path(project).exists(),
            "each project copied the legacy source into its own state dir"
        );
    }
    assert_ne!(
        Histories::sidecar_path(&json),
        Histories::sidecar_path(&bak),
        "the new state keys stay distinct"
    );
    assert!(legacy.exists(), "the legacy source is never consumed");
}

#[test]
fn sidecar_round_trips_both_stacks() {
    let mut p = fixture();
    let mut h = History::default();
    let batch = split(&p, 4.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let batch = trim_in(&p, 1.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    h.undo(&mut p).unwrap(); // done=[split], undone=[trim]
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.history.json");
    save(&h, &path);

    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains(&format!("\"version\": {HISTORY_VERSION}")),
        "{text}"
    );
    // Both stacks persist: `nile redo` runs in its own process, so a
    // session-only redo stack would be permanently empty.
    assert!(text.contains("undone"), "{text}");
    assert!(!text.contains("30/1"), "{text}");

    let mut loaded = load(&path);
    assert!(loaded.can_undo());
    assert!(loaded.can_redo());
    let mut q = p.clone();
    loaded.redo(&mut q).unwrap(); // the trim reapplies
    assert_eq!(clip_ids(&q), vec![1, 2, 3]);
    // and both entries still undo, newest first
    loaded.undo(&mut q).unwrap();
    loaded.undo(&mut q).unwrap(); // the split undoes
    assert_eq!(clip_ids(&q), vec![1, 2]);
}

#[test]
fn the_sidecar_keys_stacks_by_sequence() {
    let mut p = fixture();
    let mut first = History::default();
    let batch = split(&p, 4.0).unwrap();
    first.apply(&mut p, batch, 0).unwrap();
    let mut second = History::default();
    let batch = split(&p, 1.0).unwrap();
    second.apply(&mut p, batch, 0).unwrap();
    let mut all = Histories::default();
    all.set(1, first);
    all.set(2, second);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.history.json");
    all.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"stacks\""), "{text}");
    assert!(text.contains("\"1\""), "{text}");
    assert!(text.contains("\"2\""), "{text}");

    let loaded = Histories::load(&path).unwrap();
    assert_eq!(loaded.get(1).unwrap().depth(), 1);
    assert_eq!(loaded.get(2).unwrap().depth(), 1);
    assert!(loaded.get(3).is_none());
}

#[test]
fn a_v16_sidecar_is_rejected_not_misread() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.json");
    std::fs::write(&path, "{\"version\": 16, \"done\": [], \"undone\": []}").unwrap();
    assert!(Histories::load(&path).is_err());
}

#[test]
fn a_pre_v28_sidecar_is_rejected_by_version_not_shape() {
    // `stacks` is the v28 shape; a v27 sidecar has none. If serde parses the
    // body first the error is "missing field `stacks`" and the version gate
    // never runs.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.json");
    std::fs::write(&path, "{\"version\": 27, \"done\": [], \"undone\": []}").unwrap();
    let err = Histories::load(&path).unwrap_err().to_string();
    assert!(err.contains("history version 27"), "{err}");
    assert!(!err.contains("missing field"), "{err}");
}

#[test]
fn a_v29_sidecar_is_refused_after_the_v30_bump() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v29.json");
    // A real v29 body still carries the removed `start_frame`; the version
    // gate must fire before any shape/unknown-field error.
    std::fs::write(
        &path,
        r#"{"version":29,"stacks":{"1":{"done":[{"Track":{"sequence":1,"track":0,"start_frame":0,"before":[],"after":[],"annotations_before":[],"annotations_after":[],"desc":"x","playhead":0,"provenance":{"actor":"Human","at":0}}}],"undone":[]}}}"#,
    )
    .unwrap();
    let err = Histories::load(&path).unwrap_err().to_string();
    assert!(err.contains("history version 29"), "{err}");
    assert!(!err.contains("unknown field"), "{err}");
    assert!(!err.contains("missing field"), "{err}");
}

#[test]
fn a_group_round_trips_through_the_sidecar() {
    let mut p = fixture();
    let before = p.clone();
    let mut h = History::default();
    let batch = split(&p, 4.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let batch = trim_in(&p, 1.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    h.group_newest_for_test(2, "batch".into(), 0).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.history.json");
    save(&h, &path);
    let mut loaded = load(&path);
    assert_eq!(loaded.depth(), 1);
    loaded.undo(&mut p).unwrap();
    assert_eq!(without_revision(&p), without_revision(&before));
}

#[test]
fn asset_removal_sidecar_round_trips() {
    let mut p = fixture();
    let (spare, _) = p
        .add_asset("/media/spare.mp4".into(), probe_report("5"))
        .expect("asset");
    let mut h = History::default();
    h.remove_asset(&mut p, spare, 0).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.history.json");
    save(&h, &path);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"kind\": \"assets\""), "{text}");

    let mut h2 = load(&path);
    let mut p2 = p.clone();
    h2.undo(&mut p2).unwrap();
    assert!(p2.asset(spare).is_some(), "asset restored after reload");
}

#[test]
fn corrupt_and_foreign_sidecars_start_fresh() {
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("bad.json");
    std::fs::write(&bad, "not json").unwrap();
    assert!(Histories::load(&bad).is_err());

    // v2 stored raw op shapes: rejected, never misread
    let old = dir.path().join("old.json");
    std::fs::write(&old, "{\"version\": 2, \"done\": [], \"undone\": []}").unwrap();
    assert!(Histories::load(&old).is_err());
    assert!(
        History::restore(HistoryState {
            done: vec![],
            undone: vec![],
        })
        .depth()
            == 0
    );

    // A corrupt rational (zero denominator) is rejected at parse time —
    // as raw speed_num/speed_den it reached `Ratio::new` and panicked on
    // the first undo instead.
    let mut p = fixture();
    let mut h = History::default();
    let batch = split(&p, 4.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let good = dir.path().join("good.json");
    save(&h, &good);
    let text = std::fs::read_to_string(&good).unwrap();
    let bad = dir.path().join("denom.json");
    std::fs::write(
        &bad,
        text.replace("\"speed\": \"1/1\"", "\"speed\": \"5/0\""),
    )
    .unwrap();
    assert!(Histories::load(&bad).is_err());
}

#[test]
fn provenance_round_trips_through_the_sidecar() {
    let mut p = fixture();
    let mut h = History::default();
    h.set_actor(Actor::Analysis("sampler".into()));
    let batch = split(&p, 4.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let before = h.state().done.last().unwrap().provenance().clone();

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.history.json");
    save(&h, &path);
    let loaded = load(&path);
    let after = loaded.state().done.last().unwrap().provenance().clone();
    assert_eq!(after, before);
    assert!(matches!(
        after.actor,
        Actor::Analysis(name) if name == "sampler"
    ));
}

#[test]
fn annotation_history_sidecar_round_trips() {
    use nle_core::annotation::{Anchor, AnnotationKind, SourceRef};

    let mut p = fixture();
    let mut h = History::default();
    h.add_annotation(
        &mut p,
        1,
        AnnotationKind::Note {
            text: "check the cut".into(),
        },
        Anchor::Source {
            source: SourceRef::Asset { id: 1 },
            time: Seconds::new(5, 2),
        },
        0,
    )
    .unwrap();

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.history.json");
    save(&h, &path);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"sequence\": 1"), "{text}");
    assert!(text.contains("check the cut"), "{text}");

    let mut loaded = load(&path);
    let mut q = p.clone();
    loaded.undo(&mut q).unwrap();
    assert!(q.annotations.is_empty(), "the sidecar restores undo");
}

#[test]
fn a_timeline_annotation_track_change_round_trips_through_the_sidecar() {
    use nle_core::annotation::{Anchor, AnnotationKind, ClipPoint};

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
    let batch = split_on(&p, 0, 1.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let split_piece = match &p.annotation(id).unwrap().anchor {
        Anchor::Timeline { start, .. } => start.clip,
        other => panic!("unexpected anchor {other:?}"),
    };

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.history.json");
    save(&h, &path);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"annotations_after\""), "{text}");
    assert!(text.contains("\"sequence\": 1"), "{text}");

    let mut loaded = load(&path);
    let mut q = p.clone();
    loaded.undo(&mut q).unwrap();
    assert_eq!(
        q.annotation_span(q.annotation(id).unwrap()),
        Some((Seconds::new(3, 2), Seconds::new(3, 2))),
        "undo restores the pre-split anchor"
    );
    assert_ne!(split_piece, 1, "the split had re-anchored it");
}

#[test]
fn a_v33_sidecar_is_refused_after_the_v34_bump() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v33.json");
    std::fs::write(&path, r#"{"version":33,"stacks":{}}"#).unwrap();
    let err = Histories::load(&path).unwrap_err().to_string();
    assert!(err.contains("history version 33"), "{err}");
    assert!(!err.contains("missing field"), "{err}");
}

#[test]
fn a_v32_sidecar_is_refused_after_the_v33_bump() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v32.json");
    std::fs::write(&path, r#"{"version":32,"stacks":{}}"#).unwrap();
    let err = Histories::load(&path).unwrap_err().to_string();
    assert!(err.contains("history version 32"), "{err}");
    assert!(!err.contains("missing field"), "{err}");
}

#[test]
fn a_dip_color_round_trips_through_the_sidecar_and_undo() {
    let mut p = fixture();
    let before = p.clone();
    let kind = TransitionKind::Dip {
        color: Rgb {
            r: 0xfe,
            g: 0x80,
            b: 0x01,
        },
    };
    let batch =
        nle_core::edit::add_transition_on(&p, 0, 2.0, kind, Seconds::from_integer(1)).unwrap();
    let mut h = History::default();
    h.apply(&mut p, batch, 0).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.history.json");
    save(&h, &path);
    let mut loaded = load(&path);
    loaded.undo(&mut p).unwrap();
    assert_eq!(without_revision(&p), without_revision(&before));
    loaded.redo(&mut p).unwrap();
    assert!(
        p.timeline
            .video_track()
            .unwrap()
            .segments
            .iter()
            .any(|s| matches!(s, Segment::Transition(t) if t.kind == kind)),
        "redo restores the dip and its color"
    );
}

#[test]
fn a_v39_sidecar_is_refused_after_the_v40_bump() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v39.json");
    std::fs::write(&path, r#"{"version":39,"stacks":{}}"#).unwrap();
    let err = Histories::load(&path).unwrap_err().to_string();
    assert!(err.contains("history version 39"), "{err}");
    assert!(!err.contains("missing field"), "{err}");
}

#[test]
fn a_v37_sidecar_is_refused_after_the_v38_bump() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v37.json");
    std::fs::write(&path, r#"{"version":37,"stacks":{}}"#).unwrap();
    let err = Histories::load(&path).unwrap_err().to_string();
    assert!(err.contains("history version 37"), "{err}");
    assert!(!err.contains("missing field"), "{err}");
}

#[test]
fn a_v34_sidecar_is_refused_after_the_v35_bump() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v34.json");
    std::fs::write(&path, r#"{"version":34,"stacks":{}}"#).unwrap();
    let err = Histories::load(&path).unwrap_err().to_string();
    assert!(err.contains("history version 34"), "{err}");
    assert!(!err.contains("missing field"), "{err}");
}

#[test]
fn a_full_fade_owner_survives_the_sidecar_and_redo() {
    let mut p = fixture();
    let batch = nle_core::edit::add_transition_on(
        &p,
        0,
        2.0,
        TransitionKind::FadeBlack,
        Seconds::from_integer(2),
    )
    .unwrap();
    let mut h = History::default();
    h.apply(&mut p, batch, 0).unwrap();
    h.undo(&mut p).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.history.json");
    save(&h, &path);

    let mut loaded = load(&path);
    let mut q = p.clone();
    loaded.redo(&mut q).unwrap();
    let Segment::Transition(t) = &q.timeline.video_track().unwrap().segments[0] else {
        panic!("redo restores the transition-only span")
    };
    assert!(
        matches!(&t.a, TransitionSource::Clip { owner: Some(1), .. }),
        "the owner survives the sidecar and redo: {t:?}"
    );
    loaded.undo(&mut q).unwrap();
    assert_eq!(clip_ids(&q), vec![1, 2], "undo restores the consumed clip");
}

#[test]
fn a_matte_round_trips_through_the_sidecar_and_undo() {
    let mut p = fixture();
    let effect = Effect::matte(10.0, 15.0, 60.0, 50.0, 25.0);
    let batch = edit::add_effect(&p, 1, effect.clone()).expect("matte batch");
    let mut h = History::default();
    h.apply(&mut p, batch, 0).unwrap();
    let applied = p.clone();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.history.json");
    save(&h, &path);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"Matte\""), "{text}");
    let mut loaded = load(&path);
    let mut q = p.clone();
    loaded.undo(&mut q).unwrap();
    assert!(
        q.timeline
            .video_track()
            .unwrap()
            .segments
            .iter()
            .all(|s| { !matches!(s, Segment::Clip(c) if !c.effects.is_empty()) }),
        "undo removes the matte"
    );
    loaded.redo(&mut q).unwrap();
    assert_eq!(without_revision(&q), without_revision(&applied));
    assert!(q.timeline.video_track().unwrap().segments.iter().any(|s| {
        matches!(s, Segment::Clip(c) if c.id == 1 && c.effects == vec![effect.clone()])
    }));
}

#[test]
fn an_image_matte_round_trips_through_the_sidecar_and_undo() {
    let mut p = fixture();
    let effect = Effect::ImageMatte {
        path: "/masks/mask.png".into(),
        channel: nle_core::timeline::ImageMatteChannel::Alpha,
        invert: true,
        keys: Vec::new(),
        origin: Seconds::from_integer(0),
    };
    let batch = edit::add_effect(&p, 1, effect.clone()).expect("image matte batch");
    let mut h = History::default();
    h.apply(&mut p, batch, 0).unwrap();
    let applied = p.clone();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.history.json");
    save(&h, &path);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"ImageMatte\""), "{text}");
    assert!(text.contains("\"channel\": \"alpha\""), "{text}");
    assert!(text.contains("\"invert\": true"), "{text}");
    let mut loaded = load(&path);
    let mut q = p.clone();
    loaded.undo(&mut q).unwrap();
    assert!(
        q.timeline
            .video_track()
            .unwrap()
            .segments
            .iter()
            .all(|s| !matches!(s, Segment::Clip(c) if !c.effects.is_empty())),
        "undo removes the image matte"
    );
    loaded.redo(&mut q).unwrap();
    assert_eq!(without_revision(&q), without_revision(&applied));
}

#[test]
fn nested_history_sidecar_round_trips_and_rejects_v40() {
    let mut tp = TestProject::new();
    let asset = tp.add_media_secs("/media/red.mp4", "10");
    let mut p = tp.into_project();
    let video = p.video.clone();
    let child = p.add_sequence("Child", p.fps, video).unwrap();
    p.sequence_mut(child)
        .unwrap()
        .timeline
        .video_track_mut()
        .unwrap()
        .segments = vec![clip(1, asset, 0, 4)];
    p.timeline.video_track_mut().unwrap().segments =
        vec![Segment::Sequence(nle_core::timeline::NestedSequence::new(
            1,
            child,
            Seconds::from_integer(0),
            Seconds::from_integer(4),
        ))];
    let mut h = History::default();
    let batch = edit::split_on(&p, 0, 2.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(p.timeline.video_track().unwrap().segments.len(), 2);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.history.json");
    save(&h, &path);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"Sequence\""), "{text}");
    assert!(
        text.contains(&format!("\"version\": {HISTORY_VERSION}")),
        "{text}"
    );

    let mut loaded = load(&path);
    let mut q = p.clone();
    loaded.undo(&mut q).unwrap();
    assert_eq!(q.timeline.video_track().unwrap().segments.len(), 1);
    loaded.redo(&mut q).unwrap();
    assert_eq!(q.timeline.video_track().unwrap().segments.len(), 2);

    let old = dir.path().join("v40.json");
    std::fs::write(&old, r#"{"version":40,"stacks":{}}"#).unwrap();
    let err = <Histories as HistoriesStore>::load(&old)
        .unwrap_err()
        .to_string();
    assert!(err.contains("history version 40"), "{err}");
    assert!(!err.contains("missing field"), "{err}");
}
