use super::*;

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
}

#[test]
fn save_clamp_reanchors_or_drops_timeline_annotations() {
    use nle_core::provenance::{Actor, Provenance};

    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let (asset, _) = p
        .add_asset("/media/red.mp4".into(), probe("10"))
        .expect("asset");
    let off_grid = |id| {
        Segment::Clip(Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::new(301, 100),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    p.timeline.video_track_mut().unwrap().segments = vec![off_grid(1)];
    let second = p
        .add_sequence("Second", Some(Seconds::new(30, 1)), None)
        .unwrap();
    p.sequence_mut(second)
        .unwrap()
        .timeline
        .video_track_mut()
        .unwrap()
        .segments = vec![off_grid(2)];
    let anchor = |clip| Anchor::Timeline {
        start: ClipPoint {
            clip,
            source: Seconds::new(601, 200),
        },
        end: ClipPoint {
            clip,
            source: Seconds::new(601, 200),
        },
    };
    let kept_anchor = |clip| Anchor::Timeline {
        start: ClipPoint {
            clip,
            source: Seconds::new(1, 2),
        },
        end: ClipPoint {
            clip,
            source: Seconds::new(1, 2),
        },
    };
    let provenance = || Provenance {
        actor: Actor::Human,
        at: 0,
    };
    let dropped = p
        .add_annotation(
            1,
            AnnotationKind::Marker { text: None },
            anchor(1),
            provenance(),
        )
        .unwrap();
    let kept = p
        .add_annotation(
            1,
            AnnotationKind::Marker { text: None },
            kept_anchor(1),
            provenance(),
        )
        .unwrap();
    let inactive_dropped = p
        .add_annotation(
            second,
            AnnotationKind::Marker { text: None },
            anchor(2),
            provenance(),
        )
        .unwrap();
    p.validate().expect("the loaded shape is valid");
    p.invariants()
        .expect("the loaded shape satisfies invariants");

    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.json");
    p.save(&source).unwrap();
    let loaded = Project::load(&source).unwrap();
    assert!(loaded.annotation(dropped).is_some());
    assert!(loaded.annotation(inactive_dropped).is_some());

    let mut doc = Document::new(loaded);
    let out = dir.path().join("nle.json");
    doc.save(&out)
        .expect("save reconciles clamped annotations across sequences");
    let saved = Project::load(&out).unwrap();
    assert!(saved.annotation(dropped).is_none(), "stale anchor dropped");
    assert!(
        saved.annotation(inactive_dropped).is_none(),
        "the inactive sequence's stale anchor is dropped too"
    );
    assert!(
        saved.annotation(kept).is_some(),
        "a still-valid timeline anchor survives"
    );
}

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
