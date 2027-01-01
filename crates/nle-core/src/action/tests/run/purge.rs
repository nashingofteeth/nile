//! Purge stumps: undo, no-op and grid-snap recording.

use super::*;

#[test]
fn purge_is_undoable() {
    let mut p = fixture();
    // Drift clip #1 to 60.4 frames at 30 fps: purge snaps it to 60.
    if let Segment::Clip(c) = &mut p.timeline.tracks[0].segments[1] {
        c.asset_out = c.asset_in + Seconds::new(604, 300);
    }
    let mut reg = None;
    let mut h = History::default();
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::PurgeStumps { track: None },
        0.0,
    )
    .unwrap();
    assert!(out.desc.contains("purged"), "{}", out.desc);
    let span = |p: &Project| match &p.timeline.tracks[0].segments[1] {
        Segment::Clip(c) => c.asset_out - c.asset_in,
        other => panic!("expected a clip, got {other:?}"),
    };
    assert_eq!(span(&p), Seconds::from_integer(2), "snapped to 60 frames");
    run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    assert_eq!(span(&p), Seconds::new(604, 300), "the drift is back");
}

// A clean project has nothing to repair, so purge must not record an empty
// track-list change, bump the revision, or offer it to undo.
#[test]
fn purge_stumps_noop_records_nothing() {
    let mut p = fixture();
    let mut reg = None;
    let mut h = History::default();
    let depth = h.depth();
    let revision = p.revision;
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::PurgeStumps { track: None },
        0.0,
    )
    .unwrap();
    assert!(!out.changed, "{}", out.desc);
    assert!(out.desc.contains("purged 0"), "{}", out.desc);
    assert_eq!(h.depth(), depth, "no entry for a clean project");
    assert_eq!(p.revision, revision, "no model write");
}

// Same backstop as `History::apply`'s empty batch: a no-op must still refuse
// a project that does not validate, not report a clean bill of health.
#[test]
fn purge_stumps_noop_still_validates() {
    let mut p = fixture();
    p.timeline.tracks.clear(); // no video track — `validate` must say so
    let mut reg = None;
    let mut h = History::default();
    let err = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::PurgeStumps { track: None },
        0.0,
    )
    .unwrap_err();
    assert!(matches!(err, EditError::Project(_)), "{err}");
    assert!(!h.can_undo(), "a refused no-op records nothing");
}

// Changing only a gap's off-grid boundary moves no clip, so `adjusted` and
// `dropped` both stay 0 — the repaired segment list is what tells this apart
// from a clean project. It must still record one `Change::Tracks`.
#[test]
fn purge_stumps_records_a_bare_grid_snap() {
    use crate::edit::Change;

    let mut p = fixture();
    // The leading gap is 30.5 frames at 30 fps; purge snaps it to 31.
    p.timeline.tracks[0].segments[0] = Segment::Gap(Gap {
        duration: Seconds::new(61, 60),
    });
    let mut reg = None;
    let mut h = History::default();
    let revision = p.revision;
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::PurgeStumps { track: None },
        0.0,
    )
    .unwrap();
    assert!(out.changed, "{}", out.desc);
    assert!(out.desc.contains("purged 0"), "{}", out.desc);
    assert!(out.desc.contains("adjusted 0"), "{}", out.desc);
    assert_eq!(
        p.timeline.tracks[0].segments[0].duration(),
        Seconds::new(31, 30),
        "the gap landed on the grid"
    );
    assert_ne!(p.revision, revision, "the snap is a model write");
    assert_eq!(h.depth(), 1, "one track-list change");
    assert!(
        matches!(h.state().done.as_slice(), [Change::Tracks(_)]),
        "the bare snap is undoable, not re-baselined"
    );
}

#[test]
fn purge_stumps_noop_respects_deferred_annotations() {
    let mut p = fixture();
    p.annotations.push(crate::annotation::Annotation {
        id: 1,
        sequence: p.active_id(),
        kind: crate::annotation::AnnotationKind::Note {
            text: String::new(),
        },
        anchor: crate::annotation::Anchor::Sequence {
            time: Seconds::from_integer(0),
        },
        provenance: crate::provenance::Provenance::now(&crate::provenance::Actor::Human),
        status: crate::annotation::AnnotationStatus::Open,
    });
    let mut reg = None;
    let mut h = History::default();
    h.set_defer_annotations(true);
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::PurgeStumps { track: None },
        0.0,
    )
    .expect("deferred annotation does not refuse a no-op purge");
    assert!(!out.changed);
}

#[test]
fn purge_stumps_shortening_a_nested_target_refuses_nested_target_shrink() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let video = p.video.clone();
    let child = p.add_sequence("Child", p.fps, video).unwrap();
    let tiny = Seconds::new(1, 120);
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Sequence(
        crate::timeline::NestedSequence::new(1, child, Seconds::from_integer(0), tiny),
    )];
    p.sequence_mut(child)
        .unwrap()
        .timeline
        .video_track_mut()
        .unwrap()
        .segments = vec![Segment::Gap(Gap { duration: tiny })];
    p.select_sequence(child).unwrap();
    p.validate().unwrap();
    let before = p.clone();
    let mut reg = None;
    let mut h = History::default();
    let err = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::PurgeStumps { track: Some(0) },
        0.0,
    )
    .unwrap_err();
    assert!(
        matches!(
            err,
            EditError::NestedTargetShrink {
                target,
                parent: 1,
                segment: 1,
                ..
            } if target == child
        ),
        "{err:?}"
    );
    assert_eq!(p.timeline, before.timeline, "the purge rolled back");
    assert!(!h.can_undo(), "a refused purge records nothing");
}
