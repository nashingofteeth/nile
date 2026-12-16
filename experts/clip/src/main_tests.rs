use super::*;

#[test]
fn directives_resolve_in_the_workspace() {
    let dir = tempfile::tempdir().expect("temp dir");
    let session = Session {
        project: dir.path().to_path_buf(),
        manifest: Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("expert.json")),
    };
    assert_eq!(directives_path(&session, None).expect("none"), None);
    let workspace = dir.path().join("experts/clip");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let file = workspace.join("directives.json");
    std::fs::write(&file, r#"{"rules":[]}"#).expect("directives");
    assert_eq!(
        directives_path(&session, None).expect("auto"),
        Some(file.clone())
    );
    let only = workspace.join("workspace-only.json");
    std::fs::write(&only, r#"{"rules":[]}"#).expect("only");
    assert_eq!(
        directives_path(&session, Some(Path::new("workspace-only.json"))).expect("named"),
        Some(only)
    );
}

#[test]
fn the_sheet_resolves_against_the_callers_cwd() {
    let sheet = absolute_sheet(Path::new("sheet.jpg")).expect("sheet");
    assert!(sheet.is_absolute(), "{sheet:?}");
    assert!(sheet.ends_with("sheet.jpg"), "{sheet:?}");
}

#[test]
fn a_path_like_judge_bin_is_absolute_but_a_bare_name_is_not() {
    assert_eq!(
        judge_program(Path::new("opencode")).expect("bare"),
        PathBuf::from("opencode")
    );
    let resolved = judge_program(Path::new("bin/judge")).expect("path");
    assert!(resolved.is_absolute(), "{resolved:?}");
    assert!(resolved.ends_with("bin/judge"), "{resolved:?}");
}

#[test]
fn case_selection_keeps_only_known_ids() {
    let cases = vec![
        nle_expert_kit::Case::new("a", "A", nle_expert_kit::CaseState::Open),
        nle_expert_kit::Case::new("b", "B", nle_expert_kit::CaseState::Open),
    ];
    assert_eq!(choose_cases(cases.clone(), &[]).expect("all").len(), 2);
    let one = choose_cases(cases.clone(), &["b".into()]).expect("one");
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].id, "b");
    assert!(
        choose_cases(cases, &["missing".into()]).is_err(),
        "a typo must not silently distil nothing"
    );
}
