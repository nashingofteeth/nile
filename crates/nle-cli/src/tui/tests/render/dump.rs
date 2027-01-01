use super::*;

// The dump prints the model state and the grid — the diagnostic path.
#[test]
fn the_dump_prints_state_and_grid() {
    let out = dump(asset_project(), temp_project_path("t"), (40, 8), "").unwrap();
    assert!(out.contains("mode: Normal"), "{out}");
    assert!(out.contains("=== grid 40x8 ==="), "{out}");
    assert!(out.contains("clip #1"), "the model summary:\n{out}");
    // Keys reach a state first.
    let out = dump(asset_project(), temp_project_path("t"), (40, 8), "ll").unwrap();
    assert!(out.contains("playhead: 2 s"), "{out}");
}

#[test]
fn the_dump_decodes_documented_key_escapes() {
    let out = |keys: &str| {
        dump(
            asset_project(),
            temp_project_path("dump-esc"),
            (40, 8),
            keys,
        )
        .unwrap()
    };
    let first_field = |keys: &str| {
        let text = out(keys);
        text.lines()
            .find(|line| line.starts_with("mode: "))
            .unwrap_or_default()
            .split(" · ")
            .next()
            .unwrap_or_default()
            .to_string()
    };
    let assert_normal = |keys: &str, needle: &str| {
        let text = out(keys);
        assert!(
            text.contains("mode: Normal") && text.contains(needle),
            "{keys:?} should leave Normal mode with {needle:?}:\n{text}"
        );
    };

    // Literal \e and a raw ESC both cancel the command line.
    assert_normal(":x\\e", "message:");
    assert_normal(":x\x1b", "message:");
    // Literal \n and a raw newline both submit the command.
    assert_normal(":x\\n", "unknown command: x");
    assert_normal(":x\n", "unknown command: x");

    // A raw tab reaches Tab; only the documented escapes are decoded, so a
    // literal backslash-t stays two ordinary characters.
    assert_eq!(
        first_field(":\t"),
        r#"mode: Command("")"#,
        "a raw tab reaches Tab"
    );
    assert_eq!(
        first_field(":\\t"),
        r#"mode: Command("\\t")"#,
        "literal \\t is not a documented escape"
    );
}

// The dump is read-only: it runs on a copy, so an editing key changes
// nothing in the source project and a second dump sees the same model.
#[test]
fn the_dump_does_not_touch_the_project() {
    let path = temp_project_path("dump-ro");
    asset_project().save(&path).unwrap();
    let before = std::fs::read(&path).unwrap();
    // `lllx` creates a blend at the 3 s cut — an edit that saves.
    let first = dump(Project::load(&path).unwrap(), path.clone(), (40, 8), "lllx").unwrap();
    assert_eq!(
        std::fs::read(&path).unwrap(),
        before,
        "the source project is untouched"
    );
    let second = dump(Project::load(&path).unwrap(), path.clone(), (40, 8), "lllx").unwrap();
    let model = |s: &str| s.lines().nth(1).unwrap_or_default().to_string();
    assert_eq!(
        model(&first),
        model(&second),
        "the second dump starts from the same model"
    );
    assert!(
        first.starts_with(&format!("project: {}\n", path.display())),
        "the dump names what it diagnosed:\n{first}"
    );
}

// The scratch copy is a save path: it must clamp to the media like every
// `Document::save`, while the source file stays exactly as it was.
#[test]
fn the_dump_clamps_its_scratch_copy_without_touching_the_source() {
    let path = temp_project_path("dump-clamp");
    let p = asset_project();
    p.save(&path).unwrap();
    let before = std::fs::read(&path).unwrap();
    // The loaded file is valid; an in-memory session can still carry a
    // bound the media later shortens. The dump clamps its scratch copy.
    let mut loaded = Project::load(&path).unwrap();
    let TimelineSegment::Clip(clip) = &mut loaded.timeline.tracks[0].segments[0] else {
        panic!("the fixture starts with clip #1")
    };
    clip.asset_out = Seconds::from_integer(20); // the asset is 10 s

    let out = dump(loaded, path.clone(), (40, 8), "").unwrap();
    assert!(
        out.contains("(src 1–10)"),
        "the scratch model is clamped to the asset:\n{out}"
    );
    assert!(
        !out.contains("(src 1–20)"),
        "the out-of-media bound did not reach the dump:\n{out}"
    );
    assert_eq!(
        std::fs::read(&path).unwrap(),
        before,
        "the source file is untouched"
    );
}

#[test]
fn the_dump_does_not_migrate_a_legacy_register() {
    let path = temp_project_path("dump-legacy-register");
    asset_project().save(&path).unwrap();
    let reg = nle_core::Register {
        entries: vec![nle_core::RegisterEntry {
            segment: TimelineSegment::Gap(TimelineGap {
                duration: Seconds::from_integer(2),
            }),
            path: None,
        }],
    };
    nle_store::save_register(&path, Some(&reg)).unwrap();
    let new = nle_store::register_path(&path);
    let legacy = path.with_extension("clipboard.json");
    std::fs::copy(&new, &legacy).unwrap();
    std::fs::remove_file(&new).unwrap();

    let _ = dump(Project::load(&path).unwrap(), path.clone(), (40, 8), "").unwrap();
    assert!(
        !new.exists(),
        "the dump must not copy a legacy register into the source state dir"
    );
    assert!(legacy.exists(), "the legacy sidecar is left alone");
}

#[test]
fn the_dump_restores_the_active_track() {
    use super::super::view_state;
    let path = temp_project_path("dump-track");
    let mut p = asset_project();
    p.timeline.add_track(TrackKind::Audio);
    p.save(&path).unwrap();
    view_state::save(
        &path,
        view_state::SessionState {
            view: Default::default(),
            active_track: 1,
            pool_marks: Default::default(),
        },
    )
    .unwrap();

    let out = dump(Project::load(&path).unwrap(), path, (40, 8), "").unwrap();
    assert!(
        out.contains("active: a1"),
        "the saved track is active:\n{out}"
    );
}

#[test]
fn the_dump_carries_the_saved_undo_history() {
    let path = temp_project_path("dump-undo");
    let mut doc = Document::new(asset_project());
    doc.edit_tracks(0, |p| {
        p.timeline.add_track(TrackKind::Audio);
        Ok("added track a1".to_string())
    })
    .unwrap();
    doc.save(&path).unwrap();
    doc.save_history(&path).unwrap();

    // `u` only works if the dump loaded the sidecar: `App::new` starts with
    // an empty stack, so this is the distinguishing case.
    let out = dump(Project::load(&path).unwrap(), path, (40, 8), "u").unwrap();
    assert!(out.contains("message: \"undo: added track a1\""), "{out}");
    assert!(!out.contains("  a1"), "the added track is undone:\n{out}");
}

// A hostile scratch root (a path under a regular file) used to panic in
// `edit --dump` with exit 101, breaking the CLI's 0/1/2-only contract.
#[test]
fn dump_reports_a_scratch_dir_it_cannot_create() {
    let dir = tempfile::tempdir().unwrap();
    let blocker = dir.path().join("not-a-dir");
    std::fs::write(&blocker, b"x").unwrap();
    let root = blocker.join("child");
    let err = dump_with_dir(
        asset_project(),
        temp_project_path("dump-scratch"),
        (40, 8),
        "",
        root.clone(),
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("nle-dump-"), "{err}");
    assert!(
        err.contains(&format!("{}", root.display())),
        "the error names the scratch root: {err}"
    );
}

#[test]
fn the_dump_reads_a_legacy_history_sidecar_without_migrating() {
    let path = temp_project_path("dump-legacy-history");
    let mut doc = Document::new(asset_project());
    doc.edit_tracks(0, |p| {
        p.timeline.add_track(TrackKind::Audio);
        Ok("added track a1".to_string())
    })
    .unwrap();
    doc.save(&path).unwrap();
    doc.save_history(&path).unwrap();
    let current = nle_core::edit::Histories::sidecar_path(&path);
    let legacy = path.with_extension("history.json");
    std::fs::copy(&current, &legacy).unwrap();
    std::fs::remove_file(&current).unwrap();

    let out = dump(Project::load(&path).unwrap(), path.clone(), (40, 8), "u").unwrap();
    assert!(out.contains("message: \"undo: added track a1\""), "{out}");
    assert!(!out.contains("  a1"), "the added track is undone:\n{out}");
    assert!(
        !current.exists(),
        "the dump must not migrate the legacy history"
    );
    assert!(legacy.exists(), "the legacy sidecar is left where it was");
}

#[test]
fn the_dump_refuses_a_corrupt_history_sidecar() {
    let path = temp_project_path("dump-corrupt-history");
    asset_project().save(&path).unwrap();
    let current = nle_core::edit::Histories::sidecar_path(&path);
    std::fs::create_dir_all(current.parent().unwrap()).unwrap();
    std::fs::write(&current, "{corrupt").unwrap();
    let err = dump(Project::load(&path).unwrap(), path, (40, 8), "").unwrap_err();
    assert!(format!("{err:#}").contains("loading history"), "{err:#}");
}

#[test]
fn the_dump_starts_at_the_stored_playhead() {
    let path = temp_project_path("dump-playhead");
    let mut p = asset_project();
    p.playhead = Seconds::new(3, 2); // 1.5 s, frame 45 at 30 fps
    p.save(&path).unwrap();

    let out = dump(Project::load(&path).unwrap(), path, (40, 8), "").unwrap();
    assert!(
        out.contains("playhead: 1.5 s (f45)"),
        "the dump reports the stored cursor:\n{out}"
    );
    // The timeline marker row (one track, no gutter) draws the playhead at
    // the same quantized column as the live loop.
    let x = 1 + marker_col(1.5, 7.0, 38) as usize;
    let grid: Vec<&str> = out
        .lines()
        .skip_while(|line| *line != "=== grid 40x8 ===")
        .skip(4)
        .take(8)
        .collect();
    let marker = grid.iter().any(|line| line.chars().nth(4 + x) == Some('▏'));
    assert!(
        marker,
        "the rendered grid marks the stored playhead at x={x}:\n{out}"
    );
}
