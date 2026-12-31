use super::*;

#[test]
fn a_foreign_legacy_history_write_is_stale() {
    let (dir, path) = seeded();
    let mut doc = Document::new(Project::load(&path).unwrap());
    doc.edit(
        &Action::TrackAdd {
            kind: nle_core::TrackKind::Audio,
        },
        0.0,
        &mut None,
    )
    .unwrap();
    doc.save_history(&path).unwrap();
    let current = Histories::sidecar_path(&path);
    let legacy = nle_store::state::legacy_history_path(&path);
    std::fs::copy(&current, &legacy).unwrap();
    std::fs::remove_file(&current).unwrap();

    let mut session = Session::load(&path).unwrap();
    let project_before = std::fs::read(&path).unwrap();
    std::fs::write(&legacy, b"foreign legacy\n").unwrap();
    assert!(session.changed_on_disk(), "legacy edit is foreign");
    session.set_playhead(1.0);
    let error = session
        .save_project()
        .expect_err("a foreign legacy write refuses the save");
    assert!(
        matches!(&error, SessionError::Stale(file) if file.ends_with("p.history.json")),
        "{error}"
    );
    assert_eq!(
        std::fs::read(&path).unwrap(),
        project_before,
        "the project was not written over a foreign legacy sidecar"
    );
    assert!(
        !current.exists(),
        "the foreign legacy was not shadowed by a current sidecar"
    );
    assert_eq!(std::fs::read(&legacy).unwrap(), b"foreign legacy\n");
    drop(dir);

    let (_dir, path) = seeded();
    let mut session = Session::load(&path).unwrap();
    let project_before = std::fs::read(&path).unwrap();
    let current = Histories::sidecar_path(&path);
    let legacy = nle_store::state::legacy_history_path(&path);
    std::fs::write(&legacy, b"foreign legacy\n").unwrap();
    assert!(session.changed_on_disk(), "new legacy sidecar is foreign");
    session.set_playhead(1.0);
    let error = session
        .save_project()
        .expect_err("a newly created legacy sidecar refuses the save");
    assert!(
        matches!(&error, SessionError::Stale(file) if file.ends_with("p.history.json")),
        "{error}"
    );
    assert_eq!(
        std::fs::read(&path).unwrap(),
        project_before,
        "the project was not written over a new foreign legacy sidecar"
    );
    assert!(!current.exists(), "no current sidecar was created");
}

#[test]
fn raw_save_with_guard_persists_a_legacy_sidecar() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("p.json");
    let mut project = Project::new();
    project.fps = Some(Seconds::from_integer(30));
    let (asset, _) = project
        .add_asset(
            "/media/red.mp4".into(),
            nle_core::testing::probe_video("10"),
        )
        .unwrap();
    project.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 1,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::new(301, 100),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })];
    project.save(&path).unwrap();
    let mut doc = Document::new(Project::load(&path).unwrap());
    doc.edit(&Action::Split { track: 0, at: 1.0 }, 0.0, &mut None)
        .unwrap();
    doc.undo().unwrap();
    doc.save_history(&path).unwrap();
    let current = Histories::sidecar_path(&path);
    let legacy = nle_store::state::legacy_history_path(&path);
    std::fs::copy(&current, &legacy).unwrap();
    std::fs::remove_file(&current).unwrap();

    let guard = WriteGuard::capture(&path);
    let original = std::fs::read(&legacy).unwrap();
    std::fs::write(&legacy, b"{}\n").unwrap();
    assert!(
        matches!(guard.check(&path), Err(SessionError::Stale(_))),
        "the guard checks the legacy sidecar too"
    );
    std::fs::write(&legacy, original).unwrap();
    let mut guard = WriteGuard::capture(&path);

    let mut raw = Document::new(Project::load(&path).unwrap());
    raw.set_playhead(2.0);
    save_with_guard(&mut raw, &path, &mut guard).unwrap();
    assert!(
        current.exists(),
        "the clamped sidecar persists at the current path"
    );
    assert_eq!(
        Project::load(&path).unwrap().playhead,
        Seconds::from_integer(2)
    );
    let mut reopened = Session::load(&path).unwrap();
    reopened
        .apply_action(&Action::Redo, 0.0)
        .expect("redo matches the clamped legacy snapshot");
    reopened
        .apply_action(&Action::Undo, 0.0)
        .expect("undo still applies after redo");
}
