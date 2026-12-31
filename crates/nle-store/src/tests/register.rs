use super::*;

fn one(segment: Segment, path: Option<PathBuf>) -> Register {
    Register {
        entries: vec![RegisterEntry { segment, path }],
    }
}

fn fixture() -> Project {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let a = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset")
        .0;
    p.timeline.video_track_mut().unwrap().segments =
        vec![gap(1), clip(1, a, 0, 3), gap(2), clip(2, a, 0, 2)];
    p
}

#[test]
fn the_register_round_trips_through_its_sidecar() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    assert_eq!(load_register(&path), None, "no file, no register");
    let reg = one(
        Segment::Gap(Gap {
            duration: Seconds::from_integer(2),
        }),
        Some(PathBuf::from("/media/red.mp4")),
    );
    save_register(&path, Some(&reg)).unwrap();
    assert_eq!(load_register(&path), Some(reg));
    save_register(&path, None).unwrap();
    assert_eq!(load_register(&path), None, "clearing removes the file");
    assert!(!register_path(&path).exists());
}

#[test]
fn a_range_round_trips_and_pastes_every_entry() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");
    let reg = Register::of_range(
        &fixture(),
        &[
            Segment::Clip(Clip {
                id: 1,
                asset: 1,
                asset_in: Seconds::from_integer(0),
                asset_out: Seconds::from_integer(2),
                speed: Seconds::from_integer(1),
                effects: Vec::new(),
                link: None,
            }),
            Segment::Gap(Gap {
                duration: Seconds::from_integer(1),
            }),
        ],
    );
    save_register(&path, Some(&reg)).unwrap();
    let loaded = load_register(&path).unwrap();
    assert_eq!(loaded.entries.len(), 2);
    assert_eq!(loaded.resolve_range(&fixture()).unwrap().len(), 2);
    assert!(matches!(
        loaded.resolve(&fixture()),
        Err(EditError::RangeRegister)
    ));
}

#[test]
fn an_old_adjacent_register_is_copied_into_the_state_directory() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("nile.json");
    let reg = one(
        Segment::Gap(Gap {
            duration: Seconds::from_integer(2),
        }),
        None,
    );
    save_register(&project, Some(&reg)).unwrap();
    let new = register_path(&project);
    let legacy = dir.path().join("nile.clipboard.json");
    std::fs::copy(&new, &legacy).unwrap();
    std::fs::remove_file(&new).unwrap();

    assert_eq!(load_register(&project), Some(reg));
    assert!(
        new.exists(),
        "the old register is copied into .nile/<project-id>/"
    );

    save_register(&project, None).unwrap();
    assert!(!new.exists());
    assert!(!legacy.exists(), "clearing removes the legacy copy too");
}

#[test]
fn register_save_and_legacy_copy_use_a_private_state_dir() {
    use std::os::unix::fs::PermissionsExt as _;

    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("nile.json");
    let reg = one(
        Segment::Gap(Gap {
            duration: Seconds::from_integer(2),
        }),
        None,
    );
    save_register(&project, Some(&reg)).unwrap();
    let new = register_path(&project);
    let state = new.parent().unwrap();
    assert_eq!(
        std::fs::metadata(state).unwrap().permissions().mode() & 0o777,
        0o700,
        "clipboard state dir is private"
    );
    assert_eq!(
        std::fs::metadata(&new).unwrap().permissions().mode() & 0o777,
        0o600,
        "clipboard sidecar is private"
    );

    let legacy = dir.path().join("nile.clipboard.json");
    std::fs::copy(&new, &legacy).unwrap();
    std::fs::set_permissions(&legacy, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::remove_dir_all(state).unwrap();
    assert_eq!(load_register(&project), Some(reg));
    assert_eq!(
        std::fs::metadata(state).unwrap().permissions().mode() & 0o777,
        0o700,
        "migration recreates the state dir private"
    );
    assert_eq!(
        std::fs::metadata(&new).unwrap().permissions().mode() & 0o777,
        0o600,
        "migrated clipboard does not inherit 0644"
    );
}

#[test]
fn clearing_a_register_reports_a_removal_failure() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("nile.json");
    let path = register_path(&project);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::create_dir(&path).unwrap();

    let error = save_register(&project, None).expect_err("a directory blocks removal");
    assert!(
        error.kind() == std::io::ErrorKind::IsADirectory || error.raw_os_error().is_some(),
        "{error}"
    );
    assert!(path.is_dir(), "the failing path was not treated as absent");

    let legacy_project = dir.path().join("other.json");
    let legacy = dir.path().join("other.clipboard.json");
    std::fs::create_dir(&legacy).unwrap();
    let error =
        save_register(&legacy_project, None).expect_err("a directory blocks legacy removal");
    assert!(
        error.kind() == std::io::ErrorKind::IsADirectory || error.raw_os_error().is_some(),
        "{error}"
    );
    assert!(legacy.is_dir());
}

#[test]
fn the_read_only_loader_leaves_a_legacy_register_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("nile.json");
    let reg = one(
        Segment::Gap(Gap {
            duration: Seconds::from_integer(2),
        }),
        None,
    );
    save_register(&project, Some(&reg)).unwrap();
    let new = register_path(&project);
    let legacy = dir.path().join("nile.clipboard.json");
    std::fs::copy(&new, &legacy).unwrap();
    std::fs::remove_file(&new).unwrap();

    assert_eq!(load_register_without_migration(&project), Some(reg));
    assert!(
        !new.exists(),
        "a diagnostic read must not create the state-directory sidecar"
    );
    assert!(legacy.exists(), "the legacy sidecar is left alone");
}
