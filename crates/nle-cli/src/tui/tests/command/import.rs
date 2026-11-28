use super::*;

#[test]
fn import_command_reports_usage_and_parses_quoted_paths() {
    let mut app = App::new(asset_project(), temp_project_path("import-cmd"));
    assert!(import_command(&mut app, "import").contains("usage"));
    assert!(
        import_command(&mut app, "import \"unterminated").contains("unterminated"),
        "a broken quote is refused before a job starts"
    );
    assert_eq!(
        split_paths(r#"one.mp4 "two files.mov" 'three four.mp4'"#).unwrap(),
        vec!["one.mp4", "two files.mov", "three four.mp4"]
    );
    assert_eq!(
        split_paths(r"one\ two.mp4").unwrap(),
        vec!["one two.mp4"],
        "backslash escapes spaces too"
    );
}

#[test]
fn missing_import_paths_are_reported_by_expansion() {
    let (files, errors) =
        crate::cmd::import::expand_import_paths(&[PathBuf::from("/no/such/file.xyz")]);
    assert!(files.is_empty());
    assert!(errors[0].contains("not found"), "{errors:?}");
}

#[test]
fn tab_completes_an_import_path() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("solo.mp4"), b"").unwrap();
    let mut app = App::new(asset_project(), temp_project_path("complete"));
    app.mode = Mode::Command(format!("import {}/so", dir.path().display()));
    let fake = FakeMpv::new();
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE),
    );
    let Mode::Command(line) = &app.mode else {
        panic!("still on the command line")
    };
    assert_eq!(line, &format!("import {}/solo.mp4 ", dir.path().display()));
}

#[test]
fn a_directory_import_expands_to_its_immediate_media_files() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.mp4"), b"").unwrap();
    std::fs::write(dir.path().join("b.txt"), b"").unwrap();
    std::fs::write(dir.path().join("c.mov"), b"").unwrap();
    std::fs::create_dir(dir.path().join("nested")).unwrap();
    let (files, errors) = crate::cmd::import::expand_import_paths(&[dir.path().to_path_buf()]);
    assert!(errors.is_empty(), "{errors:?}");
    let names: Vec<_> = files
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["a.mp4", "c.mov"]);
}
