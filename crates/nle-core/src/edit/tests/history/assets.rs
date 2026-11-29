//! Media-pool and media-group changes recorded through `History`.

use super::*;

#[test]
fn asset_addition_is_undoable() {
    let mut p = fixture();
    let before = p.media.clone();

    let mut h = History::default();
    let (id, desc) = h
        .add_asset(&mut p, "/media/extra.mp4".into(), probe_report("5"), 42)
        .expect("asset");
    assert!(desc.contains(&format!("#{id}")), "{desc}");
    assert!(p.asset(id).is_some(), "pooled");
    assert_eq!(p.media.len(), before.len() + 1);

    let outcome = h.undo(&mut p).unwrap();
    assert_eq!(outcome.desc, desc, "undo names the same entry");
    assert_eq!(outcome.playhead, 42);
    assert!(p.asset(id).is_none(), "the import undoes");

    h.redo(&mut p).unwrap();
    assert!(p.asset(id).is_some(), "and redoes");
}

// The asset id space is reserved at `u32::MAX`; a batch that would spill
// into it restores the whole pool and records nothing, so no half-import

#[test]
fn a_mid_batch_asset_exhaustion_restores_the_pool_and_records_nothing() {
    let last = u32::MAX - 1;
    let mut p = Project::new();
    p.add_asset("/media/a.mp4".into(), probe_report("5"))
        .expect("asset");
    p.media[0].id = last - 1;
    let before = p.clone();
    let mut h = History::default();
    let err = h
        .add_assets(
            &mut p,
            vec![
                ("/media/b.mp4".into(), probe_report("5")),
                ("/media/c.mp4".into(), probe_report("5")),
            ],
            0,
        )
        .expect_err("the second asset would take the reserved id");
    assert!(matches!(
        err,
        EditError::Project(ProjectError::IdExhausted("asset", id)) if id == last
    ));
    assert_eq!(p, before, "the first half of the batch is rolled back");
    assert_eq!(h.depth(), 0, "no history entry for a refused batch");
    assert_eq!(p.revision, 0, "a refused batch is not a model write");
}

#[test]
fn an_exhausted_asset_id_refuses_before_recording() {
    let last = u32::MAX - 1;
    let mut p = Project::new();
    p.add_asset("/media/a.mp4".into(), probe_report("5"))
        .expect("asset");
    p.media[0].id = last;
    let before = p.clone();
    let mut h = History::default();
    assert!(matches!(
        h.add_asset(&mut p, "/media/b.mp4".into(), probe_report("5"), 0),
        Err(EditError::Project(ProjectError::IdExhausted("asset", id))) if id == last
    ));
    assert_eq!(p, before);
    assert_eq!(h.depth(), 0);
}

// Importing a path the pool already holds changed nothing, so it must record
// nothing: an entry would consume an undo step and clear the redo stack. The

#[test]
fn reimporting_a_pooled_asset_records_nothing() {
    let mut p = fixture();
    let mut h = History::default();
    let (first, _) = h
        .add_asset(&mut p, "/media/extra.mp4".into(), probe_report("5"), 0)
        .expect("asset");
    let depth = h.depth();
    let revision = p.revision;

    let (second, _) = h
        .add_asset(&mut p, "/media/extra.mp4".into(), probe_report("5"), 7)
        .expect("asset");
    assert_eq!(second, first, "the pooled id comes back");
    assert_eq!(h.depth(), depth, "no entry for a no-op");
    assert_eq!(p.revision, revision, "no model write");

    h.undo(&mut p).unwrap();
    assert!(
        p.asset(first).is_none(),
        "one undo still removes the import"
    );
}

// Setting the rate a clip already plays changed nothing, so it must record
// nothing: an entry would consume an undo step and clear the redo stack. The

#[test]
fn setting_the_current_speed_records_nothing() {
    let mut p = fixture();
    let mut h = History::default();
    // A real edit under the no-op, so the stacks are non-empty and a dead
    // entry would be visible.
    let batch = split(&p, 4.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    h.undo(&mut p).unwrap();
    let depth = h.depth();
    let revision = p.revision;

    let batch = set_speed(&p, 1, Seconds::from_integer(1)).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(h.depth(), depth, "no entry for a no-op");
    assert_eq!(p.revision, revision, "no model write");
    assert!(h.can_redo(), "the redo stack survives");
}

// A picker import of several files is one undo step: one `u` removes the

#[test]
fn batch_asset_additions_are_one_undo_step() {
    let mut p = fixture();
    let before = p.media.clone();
    let mut h = History::default();
    let ids = h
        .add_assets(
            &mut p,
            vec![
                ("/media/one.mp4".into(), probe_report("5")),
                ("/media/two.mp4".into(), probe_report("6")),
            ],
            42,
        )
        .expect("assets");
    assert_eq!(ids.len(), 2);
    assert_eq!(p.media.len(), before.len() + 2);
    assert_eq!(h.depth(), 1, "the batch is one history entry");

    let outcome = h.undo(&mut p).unwrap();
    assert_eq!(outcome.playhead, 42);
    assert_eq!(p.media, before, "one undo removes the whole batch");
    h.redo(&mut p).unwrap();
    assert_eq!(p.media.len(), before.len() + 2, "and redo restores it");
}

// Undoing an import that a clip now depends on refuses loudly (validate

#[test]
fn undoing_an_import_in_use_refuses() {
    let mut p = fixture();
    let mut h = History::default();
    let (id, _) = h
        .add_asset(&mut p, "/media/extra.mp4".into(), probe_report("5"), 0)
        .expect("asset");
    // A clip of the new asset lands on the timeline — outside the stack,
    // as if an out-of-band write put it there.
    let clip = Segment::Clip(Clip::new(
        99,
        id,
        Seconds::from_integer(0),
        Seconds::from_integer(1),
    ));
    for op in &paste_ripple(&p, &clip, 0.0).unwrap().ops {
        op.apply(&mut p).unwrap();
    }
    let err = h.undo(&mut p).unwrap_err();
    assert!(matches!(err, EditError::Project(_)), "refused: {err}");
    assert!(p.asset(id).is_some(), "the asset survived the refusal");
}

#[test]
fn asset_removal_is_undoable() {
    let mut p = fixture();
    let (spare, _) = p
        .add_asset("/media/spare.mp4".into(), probe_report("5"))
        .expect("asset");
    let before = p.media.clone();

    let mut h = History::default();
    let desc = h.remove_asset(&mut p, spare, 42).unwrap();
    assert!(desc.contains(&format!("#{spare}")), "{desc}");
    assert!(p.asset(spare).is_none(), "gone after removal");
    assert_eq!(p.media.len(), before.len() - 1);

    let outcome = h.undo(&mut p).unwrap();
    assert_eq!(outcome.desc, desc, "undo restores the same description");
    assert_eq!(outcome.playhead, 42, "and the playhead it was made from");
    assert_eq!(p.media, before, "pool restored exactly (order and ids)");

    h.redo(&mut p).unwrap();
    assert!(p.asset(spare).is_none(), "redo removes it again");
}

// If the pool changed outside the stack, an asset undo refuses and leaves

#[test]
fn asset_history_refuses_when_pool_changed_outside() {
    let mut p = fixture();
    let (spare, _) = p
        .add_asset("/media/spare.mp4".into(), probe_report("5"))
        .expect("asset");
    let mut h = History::default();
    h.remove_asset(&mut p, spare, 0).unwrap();
    let _ = p
        .add_asset("/media/extra.mp4".into(), probe_report("5"))
        .expect("asset");
    let live = p.media.clone();

    assert!(matches!(h.undo(&mut p), Err(EditError::History(_))));
    assert_eq!(p.media, live, "failed undo left the pool untouched");
}

#[test]
fn pool_and_group_edits_are_not_manual_edits() {
    let mut p = fixture();
    let mut h = History::default();
    h.add_asset(&mut p, "/media/extra.mp4".into(), probe_report("2"), 0)
        .expect("asset");
    let part = crate::group::MediaPart {
        asset: 1,
        group_start: Seconds::from_integer(0),
        file_start: Seconds::from_integer(0),
        duration: Seconds::from_integer(2),
    };
    h.add_group(&mut p, "CAM 3", vec![part], 0).expect("group");
    assert_eq!(
        p.active_sequence().manual_edits,
        0,
        "pool and group state is project-wide, not a sequence edit"
    );
}

// If the group list changed outside the stack, a group undo refuses and

#[test]
fn group_history_refuses_when_groups_changed_outside() {
    let mut p = fixture();
    let mut h = History::default();
    let part = crate::group::MediaPart {
        asset: 1,
        group_start: Seconds::from_integer(0),
        file_start: Seconds::from_integer(0),
        duration: Seconds::from_integer(2),
    };
    h.add_group(&mut p, "CAM 3", vec![part.clone()], 0).unwrap();
    p.add_group("OTHER", vec![part]).unwrap();
    let live = p.groups.clone();

    assert!(matches!(h.undo(&mut p), Err(EditError::History(_))));
    assert_eq!(p.groups, live, "failed undo left the groups untouched");
}
