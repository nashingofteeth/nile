//! Track list actions: add/mute/rm and their undo identity.

use super::*;

#[test]
fn track_edits_are_undoable() {
    let mut p = fixture();
    let mut reg = None;
    let mut h = History::default();

    // Add → undo → redo.
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::TrackAdd {
            kind: TrackKind::Audio,
        },
        0.0,
    )
    .unwrap();
    assert_eq!(p.timeline.tracks.len(), 2);
    run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    assert_eq!(p.timeline.tracks.len(), 1, "the add undoes");
    run_action(&mut p, &mut h, &mut reg, &Action::Redo, 0.0).unwrap();
    assert_eq!(p.timeline.tracks.len(), 2, "and redoes");

    // Sync → undo restores the flag; the master refuses off.
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::TrackSync {
            track: 1,
            sync: false,
        },
        0.0,
    )
    .unwrap();
    assert!(!p.timeline.track(1).unwrap().sync);
    run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    assert!(p.timeline.track(1).unwrap().sync, "the sync off undoes");
    run_action(&mut p, &mut h, &mut reg, &Action::Redo, 0.0).unwrap();
    assert!(!p.timeline.track(1).unwrap().sync, "and redoes");
    assert!(
        run_action(
            &mut p,
            &mut h,
            &mut reg,
            &Action::TrackSync {
                track: 0,
                sync: false,
            },
            0.0,
        )
        .is_err(),
        "the base video track cannot opt out"
    );
    assert!(p.timeline.track(0).unwrap().sync);

    // Mute → undo restores the flag.
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::TrackMute { track: 1 },
        0.0,
    )
    .unwrap();
    assert!(p.timeline.track(1).unwrap().muted);
    run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    assert!(!p.timeline.track(1).unwrap().muted, "the mute undoes");

    // Put a clip on the new track through the catalog (so the stack
    // stays in step), then remove the track: undo brings it back with
    // its clip.
    let a = p.media[0].id;
    let clip = Segment::Clip(Clip {
        id: 0,
        asset: a,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(2),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    });
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Paste {
            track: 1,
            at: 0.0,
            ripple: true,
            segment: Some(clip),
        },
        0.0,
    )
    .unwrap();
    assert_eq!(p.timeline.track(1).unwrap().segments.len(), 1);
    run_action(&mut p, &mut h, &mut reg, &Action::TrackRm { track: 1 }, 0.0).unwrap();
    assert_eq!(p.timeline.tracks.len(), 1);
    run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    assert_eq!(p.timeline.tracks.len(), 2, "the track is back");
    assert_eq!(
        p.timeline.track(1).unwrap().segments.len(),
        1,
        "with its clip"
    );
}

#[test]
fn a_refused_track_edit_leaves_the_project_alone() {
    let mut p = fixture();
    let mut h = History::default();
    // Removing the only video track fails validation — and the snapshot
    // is rolled back, not left half-applied.
    let err = h.edit_tracks(&mut p, 0, |p| {
        p.timeline.tracks.remove(0);
        Ok("removed the only video track".to_string())
    });
    assert!(err.is_err(), "a project needs a video track");
    assert_eq!(p.timeline.tracks.len(), 1, "the edit rolled back");
    assert!(!h.can_undo(), "nothing was recorded");
}

#[test]
fn a_track_list_changed_outside_the_stack_refuses_to_undo() {
    let mut p = fixture();
    let mut reg = None;
    let mut h = History::default();
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::TrackAdd {
            kind: TrackKind::Audio,
        },
        0.0,
    )
    .unwrap();
    // Something (a stale sidecar, an out-of-band write) moved the tracks.
    p.timeline.add_track(TrackKind::Video);
    assert!(matches!(
        run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0),
        Err(EditError::History(_))
    ));
}

#[test]
fn an_idempotent_sync_reports_no_change() {
    let mut p = fixture();
    let mut reg = None;
    let mut h = History::default();
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::TrackAdd {
            kind: TrackKind::Video,
        },
        0.0,
    )
    .unwrap();
    let depth = h.depth();
    let outcome = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::TrackSync {
            track: 1,
            sync: true,
        },
        0.0,
    )
    .unwrap();
    assert!(!outcome.changed, "already synced is not a project change");
    assert_eq!(h.depth(), depth, "and records no undo entry");
}

#[test]
fn removing_a_track_from_a_nested_target_refuses_nested_target_shrink() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let asset = p
        .add_asset("/media/a.mp4".into(), crate::testing::probe_report("10"))
        .unwrap()
        .0;
    let video = p.video.clone();
    let child = p.add_sequence("Child", p.fps, video).unwrap();
    p.timeline.video_track_mut().unwrap().segments =
        vec![Segment::Sequence(crate::timeline::NestedSequence::new(
            1,
            child,
            Seconds::from_integer(0),
            Seconds::from_integer(2),
        ))];
    p.sequence_mut(child)
        .unwrap()
        .timeline
        .video_track_mut()
        .unwrap()
        .segments = vec![crate::testing::clip(1, asset, 0, 1)];
    let audio = p
        .sequence_mut(child)
        .unwrap()
        .timeline
        .add_track(TrackKind::Audio);
    p.sequence_mut(child).unwrap().timeline.tracks[audio].segments =
        vec![crate::testing::clip(2, asset, 0, 2)];
    p.select_sequence(child).unwrap();
    p.validate().unwrap();
    let before = p.clone();
    let mut h = History::default();
    let mut reg = None;
    let err = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::TrackRm { track: audio },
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
    assert!(
        err.to_string().contains("is nested by sequence #1"),
        "{err}"
    );
    assert_eq!(p.timeline, before.timeline, "the track removal rolled back");
    assert_eq!(
        p.sequence(1).unwrap(),
        before.sequence(1).unwrap(),
        "the parent sequence is untouched"
    );
    assert!(!h.can_undo(), "a refused edit records nothing");
    assert_eq!(p.revision, before.revision, "a refused edit does not bump");
}
