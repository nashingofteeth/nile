//! Core stack behaviour: batching, depth, staleness and playhead restore.

use super::*;

#[test]
fn failed_batches_leave_no_trace() {
    let p = fixture();
    let h = History::default();
    assert!(trim_in(&p, 99.0).is_err()); // past the end
    assert_eq!(clip_ids(&p), vec![1, 2]);
    assert_eq!(p.timeline.end(), Seconds::from_integer(5));
    let _ = h;
}

#[test]
fn a_group_undoes_and_redoes_as_one_step() {
    let mut p = fixture();
    let before = p.clone();
    let mut h = History::default();
    let batch = split(&p, 4.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let batch = trim_in(&p, 1.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let after = p.clone();
    assert_eq!(
        p.active_sequence().manual_edits,
        2,
        "each recorded edit counts once"
    );

    h.group_newest(2, "batch: split + trim".into(), 0).unwrap();
    assert_eq!(h.depth(), 1, "the two entries became one");
    assert_eq!(
        p.active_sequence().manual_edits,
        2,
        "grouping wraps already-counted children, it does not recount"
    );

    let undone = h.undo(&mut p).unwrap();
    assert_eq!(undone.desc, "batch: split + trim");
    assert_eq!(without_revision(&p), without_revision(&before));
    assert!(h.can_redo());

    h.redo(&mut p).unwrap();
    assert_eq!(without_revision(&p), without_revision(&after));
}

#[test]
fn clamp_notes_are_collected_for_preview() {
    let mut p = fixture();
    let mut h = History::default();
    let batch = Batch {
        ops: vec![EditOp::Insert {
            track: 0,
            index: 0,
            segment: Segment::Clip(Clip {
                id: 99,
                asset: 1,
                asset_in: Seconds::from_integer(0),
                asset_out: Seconds::from_integer(99),
                speed: Seconds::from_integer(1),
                effects: Vec::new(),
                link: None,
            }),
        }],
        desc: "paste long clip".into(),
        ..Batch::default()
    };
    h.apply(&mut p, batch, 0).unwrap();
    let warnings = h.drain_warnings();
    assert!(
        warnings.iter().any(|w| w.contains("clip #99")),
        "{warnings:?}"
    );
    assert!(h.drain_warnings().is_empty(), "draining is one-shot");
}

#[test]
fn a_no_op_track_edit_records_nothing() {
    let mut p = fixture();
    let mut h = History::default();
    let before = h.depth();
    h.edit_tracks(&mut p, 0, |_| Ok("nothing changed".into()))
        .expect("no-op edit");
    assert_eq!(h.depth(), before, "a no-op closure is not an undo step");
}

#[test]
fn edit_tracks_clamps_clip_bounds_before_recording() {
    let mut p = fixture();
    let mut h = History::default();
    h.edit_tracks(&mut p, 0, |p| {
        if let Segment::Clip(c) = &mut p.timeline.tracks[0].segments[0] {
            c.asset_out = Seconds::from_integer(99);
        }
        Ok("stretch".into())
    })
    .unwrap();
    let clamped = clip_by_id(&p, 1);
    assert_eq!(
        clamped.asset_out,
        Seconds::from_integer(10),
        "the media clamp is inside the recorded change"
    );
    assert!(
        h.drain_warnings().iter().any(|w| w.contains("clip #1")),
        "the clamp reports its repair"
    );
    h.undo(&mut p).unwrap();
    assert_eq!(clip_by_id(&p, 1).asset_out, Seconds::from_integer(3));
}

#[test]
fn undo_refuses_a_change_recorded_for_another_sequence() {
    let mut p = fixture();
    let mut h = History::default();
    let batch = split_on(&p, 0, 4.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let second = p
        .add_sequence("Copy", Some(Seconds::from_integer(30)), None)
        .unwrap();
    let source = p.sequence(1).unwrap().timeline.clone();
    p.sequence_mut(second).unwrap().timeline = source;
    let mut histories = Histories::default();
    histories.set(second, h);
    let mut forged = crate::document::Document::with_histories(p, histories);
    forged.select_sequence(second).unwrap();
    let before = forged.project().clone();
    let err = forged.undo().unwrap_err();
    assert!(
        matches!(err, EditError::History(_)),
        "a cross-sequence stack must refuse: {err}"
    );
    assert_eq!(
        without_revision(forged.project()),
        without_revision(&before),
        "the wrong sequence was not rewritten"
    );
}

#[test]
fn a_raw_batch_with_a_missing_track_refuses() {
    let mut p = fixture();
    let mut h = History::default();
    let batch = Batch {
        ops: vec![EditOp::Insert {
            track: 9,
            index: 0,
            segment: Segment::Gap(Gap {
                duration: Seconds::from_integer(1),
            }),
        }],
        desc: "bad track".into(),
        ..Batch::default()
    };
    assert!(matches!(
        h.apply(&mut p, batch, 0),
        Err(EditError::TrackNotFound(9))
    ));
}

#[test]
fn a_clamp_repair_on_another_track_is_recorded() {
    let mut p = fixture();
    let asset = p.media[0].id;
    let ti = p.timeline.add_track(TrackKind::Video);
    // A hand-edited neighbour reading past EOF. `validate` accepts it (it does
    // not compare bounds to the asset duration), so only `clamp_project`
    // repairs it — on a track this batch does not touch.
    p.timeline.tracks[ti].segments = vec![Segment::Clip(Clip {
        id: 50,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(99),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })];
    let mut h = History::default();
    // A valid edit on track 0; `trim_out` addresses the first video track.
    let batch = trim_out(&p, 1.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let repaired_out = |p: &Project| match &p.timeline.tracks[ti].segments[0] {
        Segment::Clip(c) => c.asset_out,
        other => panic!("expected the neighbour clip, got {other:?}"),
    };
    assert_eq!(
        repaired_out(&p),
        Seconds::from_integer(10),
        "the neighbour is clamped to its media"
    );

    h.undo(&mut p).unwrap();
    assert_eq!(
        repaired_out(&p),
        Seconds::from_integer(99),
        "undo restores the neighbour's pre-edit bounds too"
    );
    assert_eq!(
        clip_by_id(&p, 1).asset_out,
        Seconds::from_integer(3),
        "track 0 is restored as well"
    );
    h.redo(&mut p).unwrap();
    assert_eq!(repaired_out(&p), Seconds::from_integer(10));
}

#[test]
fn a_one_track_edit_does_not_snapshot_the_other_tracks() {
    // Multi-track project, but this batch needs no clamp repair off its own
    // track, so history records the cheap `Change::Track`. Prove it: mutate
    // the untouched track outside the stack, then undo. A whole-list
    // `Change::Tracks` would refuse on exact equality; the single-track
    // snapshot must still succeed.
    let mut p = two_track_fixture(); // video clip #1 on track 0, audio #10 on 1
    let mut h = History::default();
    let batch = trim_out(&p, 1.0).unwrap(); // valid edit on track 0 only
    h.apply(&mut p, batch, 0).unwrap();

    p.timeline.tracks[1].segments.push(Segment::Gap(Gap {
        duration: Seconds::from_integer(1),
    }));
    h.undo(&mut p).unwrap();
    assert_eq!(
        clip_by_id(&p, 1).asset_out,
        Seconds::from_integer(3),
        "the edited track is restored"
    );
    assert!(
        matches!(
            p.timeline.tracks[1].segments.last(),
            Some(Segment::Gap(g)) if g.duration == Seconds::from_integer(1)
        ),
        "undo left the out-of-band change on the other track alone"
    );
}

#[test]
fn media_groups_are_undoable() {
    let mut p = fixture();
    let mut h = History::default();
    let part = crate::group::MediaPart {
        asset: 1,
        group_start: Seconds::from_integer(0),
        file_start: Seconds::from_integer(0),
        duration: Seconds::from_integer(2),
    };
    let id = h.add_group(&mut p, "CAM 3", vec![part], 42).expect("group");
    assert_eq!(p.groups.len(), 1);
    let undone = h.undo(&mut p).unwrap();
    assert!(undone.desc.contains("add media group"));
    assert!(p.groups.is_empty());
    h.redo(&mut p).unwrap();
    assert_eq!(p.groups[0].id, id);
    let removed = h.remove_group(&mut p, id, 0).unwrap();
    assert!(removed.contains("remove media group"));
    assert!(p.groups.is_empty());
    h.undo(&mut p).unwrap();
    assert_eq!(p.groups[0].id, id);
}

#[test]
fn history_stores_and_returns_the_playhead_frame() {
    let mut p = fixture();
    let mut h = History::default();
    let batch = split(&p, 4.0).unwrap();
    h.apply(&mut p, batch, 42).unwrap();
    // trim the tail of clip #1 at 1.0 (it spans [0..2)).
    let batch = trim_out(&p, 1.0).unwrap();
    h.apply(&mut p, batch, 90).unwrap();
    // undo returns the frame its edit was made from
    assert_eq!(h.undo(&mut p).unwrap().playhead, 90);
    assert_eq!(h.undo(&mut p).unwrap().playhead, 42);
    // redo returns the same frame (re-applies that edit)
    assert_eq!(h.redo(&mut p).unwrap().playhead, 42);
    // out-of-range frames can't occur (stored verbatim)
    assert_eq!(h.undo(&mut p).unwrap().playhead, 42);
}

#[test]
fn persisted_edits_undo_by_topology_after_reload() {
    let mut p = fixture();
    let mut h = History::default();
    let batch = split(&p, 4.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let batch = trim_in(&p, 1.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let snapshot = clip_by_id(&p, 1);
    let batch = paste_ripple(&p, &Segment::Clip(snapshot.clone()), 2.5).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    // Restart simulation: project and history both reloaded.
    // The reloaded project is in the post-edit state; history is purely
    // from the serialized snapshot.
    let saved_project = serde_json::to_string(&p).unwrap();
    let mut p2: Project = serde_json::from_str(&saved_project).unwrap();
    let mut h2 = roundtrip(&h);
    h2.undo(&mut p2).unwrap(); // paste_ripple
    h2.undo(&mut p2).unwrap(); // trim_in
    let outcome = h2.undo(&mut p2).unwrap(); // split
    assert!(outcome.desc.contains("split"), "{}", outcome.desc);
    assert_eq!(clip_ids(&p2), vec![1, 2]);
    assert_eq!(clip_by_id(&p2, 2).asset_out, Seconds::from_integer(2));
    assert_eq!(p2.timeline.end(), Seconds::from_integer(5));
    // redo was rebuilt live in-session
    assert!(h2.can_redo());
    h2.redo(&mut p2).unwrap();
    assert_eq!(clip_ids(&p2), vec![1, 2, 3]);
}

#[test]
fn stale_history_fails_cleanly_on_edited_project() {
    let mut p = fixture();
    let mut h = History::default();
    let batch = split(&p, 4.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    // Hand-edit outside undo: renumber a clip id.
    let mut p2 = fixture();
    if let Segment::Clip(c) = &mut p2.timeline.video_track_mut().unwrap().segments[2] {
        c.id = 99;
    }
    let mut h2 = roundtrip(&h);
    assert!(matches!(h2.undo(&mut p2), Err(EditError::History(_))));
    // project untouched by the failed undo
    assert_eq!(clip_ids(&p2), vec![1, 99]);
    assert_eq!(p2.timeline.end(), Seconds::from_integer(5));
}

// An unused pooled asset can be removed and undone; the whole pool is

#[test]
fn history_atom_is_lossless_for_speed_clips() {
    // A rate conform's source range is off the project grid. The old
    // frame-count Atom quantized it on every undo, perturbing the clip
    // until a zero-frame sliver failed validation. The Atom now carries
    // exact source times, so it round-trips bit-for-bit.
    let mut p = fixture(); // fps 30, clip #1 first
    let c = Clip {
        id: 1,
        asset: 1,
        asset_in: Seconds::new(101 * 1001, 30000),
        asset_out: Seconds::new(921 * 1001, 30000),
        speed: Seconds::new(1001, 1250),
        effects: Vec::new(),
        link: None,
    };
    p.timeline.video_track_mut().unwrap().segments[0] = Segment::Clip(c.clone());
    let mut h = History::default();
    let batch = trim_out(&p, 1.0).unwrap(); // edit the same track
    h.apply(&mut p, batch, 0).unwrap();
    h.undo(&mut p).unwrap();
    let Segment::Clip(restored) = &p.timeline.video_track().unwrap().segments[0] else {
        panic!("expected clip")
    };
    assert_eq!(*restored, c, "the conform clip round-trips exactly");
}

#[test]
fn history_depth_is_capped_and_redo_clears() {
    let mut p = fixture();
    let mut h = History::default();
    let snapshot = clip_by_id(&p, 1);
    for _ in 0..(MAX_HISTORY + 5) {
        let end = p.timeline.end();
        let end_f = *end.numer() as f64 / *end.denom() as f64;
        let batch = paste_ripple(&p, &Segment::Clip(snapshot.clone()), end_f + 10.0).unwrap();
        h.apply(&mut p, batch, 0).unwrap();
    }
    assert_eq!(h.depth(), MAX_HISTORY);
    // cap survives a snapshot/restore round trip
    assert_eq!(roundtrip(&h).depth(), MAX_HISTORY);

    // a new edit clears the redo stack
    h.undo(&mut p).unwrap();
    assert!(h.can_redo());
    let end = p.timeline.end();
    let end_f = *end.numer() as f64 / *end.denom() as f64;
    let batch = paste_ripple(&p, &Segment::Clip(snapshot.clone()), end_f + 10.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert!(!h.can_redo());
}

#[test]
fn failed_apply_restores_project_and_keeps_history_empty() {
    let mut p = fixture();
    let mut h = History::default();
    let before = p.clone();
    // A gap past the timeline limit passes op application but fails validate
    // (clamping does not touch gaps, so it cannot rescue this one).
    let bad = Segment::Gap(Gap {
        duration: Seconds::from_integer(crate::timeline::MAX_TIMELINE_SECONDS + 1),
    });
    let batch = Batch {
        ops: vec![EditOp::Replace {
            track: 0,
            index: 0,
            before: p.timeline.video_track().unwrap().segments[0].clone(),
            after: bad,
        }],
        desc: "bad edit".into(),
        ..Batch::default()
    };
    assert!(h.apply(&mut p, batch, 0).is_err());
    assert_eq!(p, before, "project untouched");
    assert_eq!(h.depth(), 0, "nothing pushed");
}

#[test]
fn a_batch_that_reintroduces_a_duplicate_segment_id_rolls_back() {
    let mut p = fixture();
    let mut h = History::default();
    let before = p.clone();
    // Replace the gap with a clip that reuses clip #1's id. The op is
    // structurally applicable; the sequence-wide uniqueness check must
    // refuse it and restore the pre-batch track.
    let duplicate = Segment::Clip(Clip {
        id: 1,
        asset: 1,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(1),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    });
    let batch = Batch {
        ops: vec![EditOp::Replace {
            track: 0,
            index: 1,
            before: p.timeline.video_track().unwrap().segments[1].clone(),
            after: duplicate,
        }],
        desc: "duplicate segment id".into(),
        ..Batch::default()
    };
    assert!(matches!(
        h.apply(&mut p, batch, 0),
        Err(EditError::Project(ProjectError::SegmentDuplicate(SEQ, 1)))
    ));
    assert_eq!(p, before, "the duplicate-id edit is rolled back");
    assert_eq!(h.depth(), 0, "nothing pushed");
}

#[test]
fn failed_undo_keeps_its_history_entry() {
    let mut p = fixture();
    let mut h = History::default();
    let batch = split(&p, 1.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let expected = p.clone();
    // External mutation: undo must refuse and keep its entry.
    p.timeline.video_track_mut().unwrap().segments.pop();
    assert!(h.undo(&mut p).is_err());
    assert_eq!(h.depth(), 1, "entry preserved for retry");
    assert!(!h.can_redo());
    // Restoring the expected topology makes undo work again.
    p = expected;
    assert!(h.undo(&mut p).is_ok());
    assert_eq!(h.depth(), 0);
}

#[test]
fn history_entries_carry_actor_and_timestamp() {
    let mut p = fixture();
    let mut h = History::default();
    assert_eq!(h.actor(), &Actor::Human);

    let batch = split(&p, 4.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let entry = h.state().done.last().unwrap().clone();
    assert_eq!(entry.provenance().actor, Actor::Human);
    assert!(entry.provenance().at > 0, "a wall-clock timestamp");
    let undone = h.undo(&mut p).unwrap();
    assert_eq!(undone.provenance, *entry.provenance());

    h.set_actor(Actor::Agent("planner".into()));
    let batch = trim_in(&p, 1.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let state = h.state();
    let entry = state.done.last().unwrap();
    assert!(matches!(
        &entry.provenance().actor,
        Actor::Agent(name) if name == "planner"
    ));
}

#[test]
fn audio_settings_undo_and_redo_exactly() {
    use crate::project::AudioSettings;

    let mut p = fixture();
    let mut h = History::default();
    let revised = AudioSettings {
        normalize: true,
        fade_in: Seconds::new(1, 2),
        fade_out: Seconds::new(1, 4),
    };
    let desc = h.set_audio(&mut p, revised, 3).unwrap();
    assert_eq!(p.audio, revised);
    assert!(desc.contains("normalize on"), "{desc}");
    assert_eq!(h.depth(), 1);

    let outcome = h.undo(&mut p).unwrap();
    assert_eq!(p.audio, AudioSettings::default());
    assert_eq!(outcome.playhead, 3, "the edit's frame is restored");
    h.redo(&mut p).unwrap();
    assert_eq!(p.audio, revised);

    // Re-applying the live settings records nothing (no dead undo step).
    let depth = h.depth();
    h.set_audio(&mut p, revised, 0).unwrap();
    assert_eq!(h.depth(), depth);

    // An out-of-band change refuses rather than being overwritten.
    p.audio.fade_in = Seconds::from_integer(1);
    assert!(matches!(h.undo(&mut p), Err(EditError::History(_))));
    assert_eq!(p.audio.fade_in, Seconds::from_integer(1));
}

#[test]
fn deferred_empty_batch_validates_without_annotations() {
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
    let mut h = History::default();
    h.set_defer_annotations(true);
    assert!(
        !h.apply(&mut p, Batch::default(), 0)
            .expect("deferred no-op")
    );
    h.set_defer_annotations(false);
    assert!(
        h.apply(&mut p, Batch::default(), 0).is_err(),
        "the annotation still fails normal validation"
    );
}

#[test]
fn a_master_sync_repair_on_another_track_is_recorded() {
    use crate::edit::Change;

    let mut p = two_track_fixture();
    p.timeline.tracks[0].sync = false;
    let mut h = History::default();
    let batch = Batch {
        ops: vec![EditOp::Insert {
            track: 1,
            index: 0,
            segment: Segment::Gap(Gap {
                duration: Seconds::from_integer(1),
            }),
        }],
        desc: "audio gap".into(),
        ..Batch::default()
    };
    h.apply(&mut p, batch, 0).unwrap();
    assert!(p.timeline.tracks[0].sync, "clamp repaired the master flag");
    assert!(
        matches!(h.state().done.as_slice(), [Change::Tracks(_)]),
        "the whole-list change records the neighbour repair"
    );
    // The pre-edit flag is invalid by model validation (first video track
    // cannot opt out), so the recorded whole-list side captures the exact
    // repair but undo refuses to restore an invalid project.
    assert!(h.undo(&mut p).is_err());
    assert!(p.timeline.tracks[0].sync, "the invalid flag stays repaired");
}

#[test]
fn a_master_sync_repair_on_the_edited_track_is_recorded() {
    use crate::edit::Change;

    // Single-track segment edit: the repaired master flag rides in the
    // whole-list change, not a segment-only `Change::Track`.
    let mut p = fixture();
    p.timeline.tracks[0].sync = false;
    let mut h = History::default();
    let batch = trim_out(&p, 1.0).unwrap();
    assert!(h.apply(&mut p, batch, 0).unwrap());
    assert!(p.timeline.tracks[0].sync, "clamp repaired the master flag");
    let state = h.state();
    let Change::Tracks(recorded) = state.done.last().unwrap() else {
        panic!("the repair must record the whole track list");
    };
    assert!(!recorded.before[0].sync, "before keeps the pre-edit flag");
    assert!(recorded.after[0].sync, "after records the repaired flag");

    // Segments clamp back to the same list, but the sync repair still changed
    // the project: report a change instead of `Ok(false)` while mutating.
    let mut p = fixture();
    p.timeline.tracks[0].sync = false;
    let mut h = History::default();
    let same = p.timeline.tracks[0].segments[0].clone();
    let batch = Batch {
        ops: vec![EditOp::Replace {
            track: 0,
            index: 0,
            before: same.clone(),
            after: same,
        }],
        desc: "same segment".into(),
        ..Batch::default()
    };
    assert!(h.apply(&mut p, batch, 0).unwrap());
    assert!(p.timeline.tracks[0].sync);
    assert!(matches!(h.state().done.as_slice(), [Change::Tracks(_)]));

    // Multi-track project, edited track repaired: record the whole list
    // rather than a dead `Change::Track` with equal segments.
    let mut p = two_track_fixture();
    p.timeline.tracks[0].sync = false;
    let mut h = History::default();
    let same = p.timeline.tracks[0].segments[0].clone();
    let batch = Batch {
        ops: vec![EditOp::Replace {
            track: 0,
            index: 0,
            before: same.clone(),
            after: same,
        }],
        desc: "same video segment".into(),
        ..Batch::default()
    };
    assert!(h.apply(&mut p, batch, 0).unwrap());
    assert!(p.timeline.tracks[0].sync);
    let state = h.state();
    let Change::Tracks(recorded) = state.done.last().unwrap() else {
        panic!("the edited-track repair must record the whole track list");
    };
    assert!(!recorded.before[0].sync && recorded.after[0].sync);

    // A true no-op with a valid flag still reports false and records nothing.
    let mut p = fixture();
    let mut h = History::default();
    let same = p.timeline.tracks[0].segments[0].clone();
    let batch = Batch {
        ops: vec![EditOp::Replace {
            track: 0,
            index: 0,
            before: same.clone(),
            after: same,
        }],
        desc: "same segment, valid flag".into(),
        ..Batch::default()
    };
    assert!(!h.apply(&mut p, batch, 0).unwrap());
    assert_eq!(h.depth(), 0, "a no-op records no undo step");
}

#[test]
fn failed_apply_restores_master_sync_on_single_track() {
    let mut p = fixture();
    p.timeline.tracks[0].sync = false;
    let mut h = History::default();
    let before = p.clone();
    // The gap passes op application and triggers the master sync repair during
    // clamping, then fails validation; rollback must restore the full track.
    let bad = Segment::Gap(Gap {
        duration: Seconds::from_integer(crate::timeline::MAX_TIMELINE_SECONDS + 1),
    });
    let batch = Batch {
        ops: vec![EditOp::Replace {
            track: 0,
            index: 0,
            before: p.timeline.tracks[0].segments[0].clone(),
            after: bad,
        }],
        desc: "bad edit".into(),
        ..Batch::default()
    };
    assert!(h.apply(&mut p, batch, 0).is_err());
    assert!(
        !p.timeline.tracks[0].sync,
        "rollback restored the pre-edit sync flag"
    );
    assert_eq!(p, before, "a failed apply restores project equality");
    assert_eq!(h.depth(), 0, "nothing pushed");
}

#[test]
fn undo_restores_a_transition_bit_for_bit() {
    let mut p = fixture();
    let track = p.timeline.video_track_mut().unwrap();
    let idx = track.segments.len();
    let mut seg = transition_seg(50, Seconds::from_integer(1), Seconds::from_integer(3));
    if let Segment::Transition(t) = &mut seg
        && let TransitionSource::Clip { src_in, .. } = &mut t.a
    {
        *src_in = Seconds::from_integer(2);
    }
    track.segments.push(seg);
    let mut h = History::default();
    let before = p.clone();
    let batch = Batch::new(
        vec![EditOp::Remove {
            track: 0,
            index: idx,
            segment: p.timeline.video_track().unwrap().segments[idx].clone(),
        }],
        "remove transition".into(),
    );
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(
        p.timeline.video_track().unwrap().segments.len(),
        3,
        "fixture's 3 segments (the transition was removed)"
    );
    h.undo(&mut p).unwrap();
    assert_eq!(
        without_revision(&p),
        without_revision(&before),
        "the transition came back exactly"
    );
}
