//! The project-free `course report` wrapper.

use std::process::Command;

#[test]
fn report_writes_both_documents_and_merges_a_note() {
    let dir = tempfile::tempdir().expect("temp dir");
    let inventory = dir.path().join("inventory.json");
    std::fs::write(
        &inventory,
        r#"{"shoots":[{"shoot":"s1","cameras":[{"number":1,"duration":"100/1","liveness":"live"}],"mics":[{"number":1}],"sync":{"aligned":true,"note":""}}]}"#,
    )
    .expect("inventory");
    let coverage = dir.path().join("coverage.json");
    std::fs::write(
        &coverage,
        r#"{"items":{"tools.cutting":{"id":"tools.cutting","title":"Cutting felt","section":"Tools & Materials","expect":"cut felt","status":"missing","reasons":["not covered"],"hits":[]}}}"#,
    )
    .expect("coverage");
    let verify = dir.path().join("verify.json");
    std::fs::write(
        &verify,
        r#"{"items":{"tools.cutting":{"sheet":"evidence/tools.cutting/sheet.jpg"}}}"#,
    )
    .expect("verify");
    let note = dir.path().join("notes/outline.md");
    std::fs::create_dir_all(note.parent().expect("notes")).expect("notes dir");
    std::fs::write(&note, "# My outline\n\nMy own text.\n").expect("note");

    let out = dir.path().join("report");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "report",
            "--coverage",
            coverage.to_str().expect("utf-8"),
            "--inventory",
            inventory.to_str().expect("utf-8"),
            "--verify",
            verify.to_str().expect("utf-8"),
            "--out",
            out.to_str().expect("utf-8"),
            "--note",
            note.to_str().expect("utf-8"),
            "--generated-at",
            "now",
        ])
        .output()
        .expect("spawn course report");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    let materials = out.join("COURSE-MATERIALS.md");
    let pickups = out.join("pickup-shoot-list.md");
    assert_eq!(report["materials"], materials.display().to_string());
    assert_eq!(report["pickup_list"], pickups.display().to_string());
    assert_eq!(report["pickups"], 1);
    let materials_text = std::fs::read_to_string(&materials).expect("materials");
    assert!(materials_text.starts_with("# Felt Foundations"));
    assert!(materials_text.contains("## Coverage"));
    let pickup_text = std::fs::read_to_string(&pickups).expect("pickups");
    assert!(pickup_text.contains("Cutting felt"), "{pickup_text}");
    let note_text = std::fs::read_to_string(&note).expect("note");
    assert!(note_text.contains("My own text."), "{note_text}");
    assert!(note_text.contains("<!-- clipgen:begin -->"), "{note_text}");
    assert!(note_text.contains("## Source Material"), "{note_text}");
    assert!(
        !note_text.starts_with("# Felt Foundations"),
        "the note keeps its own title"
    );
}

#[test]
fn report_requires_an_output_directory() {
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args(["report", "--coverage", "/tmp/coverage.json"])
        .output()
        .expect("spawn course report");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--out"));
}

#[test]
fn report_refuses_an_empty_out() {
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args(["report", "--coverage", "/tmp/coverage.json", "--out", ""])
        .output()
        .expect("spawn course report");
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("non-empty --out"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn report_audio_needs_inventory() {
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "report",
            "--coverage",
            "/tmp/coverage.json",
            "--out",
            "/tmp/report",
            "--audio",
            "/tmp/audio.json",
        ])
        .output()
        .expect("spawn course report");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--inventory"));
}

#[test]
fn report_refuses_project_state_and_inputs() {
    let dir = tempfile::tempdir().expect("temp dir");
    let coverage = dir.path().join("coverage.json");
    std::fs::write(
        &coverage,
        r#"{"items":{"tools.cutting":{"id":"tools.cutting","title":"Cutting felt","section":"Tools & Materials","expect":"cut felt","status":"missing","reasons":[],"hits":[]}}}"#,
    )
    .expect("coverage");
    let project = dir.path().join("nile.json");
    std::fs::write(&project, "project").expect("project");
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_course"))
            .current_dir(dir.path())
            .args(["report", "--coverage", coverage.to_str().expect("utf-8")])
            .args(args)
            .output()
            .expect("spawn course report")
    };

    let out = run(&["--out", "out", "--note", project.to_str().expect("utf-8")]);
    assert!(!out.status.success());
    assert_eq!(
        std::fs::read_to_string(&project).expect("project"),
        "project"
    );
    let out = run(&["--out", ".nile/report"]);
    assert!(!out.status.success());
    let out = run(&["--out", "out", "--note", ".nile/notes.md"]);
    assert!(!out.status.success());
    let out = run(&["--out", "out", "--note", coverage.to_str().expect("utf-8")]);
    assert!(!out.status.success());
    assert_eq!(
        std::fs::read_to_string(&coverage).expect("coverage"),
        r#"{"items":{"tools.cutting":{"id":"tools.cutting","title":"Cutting felt","section":"Tools & Materials","expect":"cut felt","status":"missing","reasons":[],"hits":[]}}}"#
    );

    let out = dir.path().join("derived");
    std::fs::create_dir_all(&out).expect("derived");
    let inside = out.join("COURSE-MATERIALS.md");
    std::fs::write(&inside, "coverage").expect("inside coverage");
    let report = Command::new(env!("CARGO_BIN_EXE_course"))
        .current_dir(dir.path())
        .args([
            "report",
            "--coverage",
            inside.to_str().expect("utf-8"),
            "--out",
            "derived",
        ])
        .output()
        .expect("spawn course report");
    assert!(!report.status.success());
    assert_eq!(
        std::fs::read_to_string(&inside).expect("inside"),
        "coverage"
    );

    let out = run(&["--out", "notes", "--note", "notes/COURSE-MATERIALS.md"]);
    assert!(!out.status.success());
    assert!(!dir.path().join("notes").exists());
    let out = run(&["--out", "notes2", "--note", "notes2/pickup-shoot-list.md"]);
    assert!(!out.status.success());
    assert!(!dir.path().join("notes2").exists());
    let out = run(&["--out", "notes3", "--note", "notes3"]);
    assert!(!out.status.success());
    assert!(!dir.path().join("notes3").exists());
    let link = dir.path().join("coverage-link.md");
    std::fs::hard_link(&coverage, &link).expect("hard link");
    let out = run(&["--out", "links2", "--note", "coverage-link.md"]);
    assert!(!out.status.success());

    let out = run(&["--out", "empty", "--note", ""]);
    assert!(!out.status.success());
    assert!(!dir.path().join("empty").exists());
    let out = run(&["--out", "dot", "--note", "."]);
    assert!(!out.status.success());
    assert!(!dir.path().join("dot").exists());

    let entries = || {
        std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<Vec<_>>()
    };
    let out = run(&["--out", ".NILE/report"]);
    assert!(!out.status.success());
    assert!(!entries().contains(&std::ffi::OsString::from(".NILE")));
    let out = run(&["--out", "case", "--note", "NILE.JSON"]);
    assert!(!out.status.success());
    assert!(!entries().contains(&std::ffi::OsString::from("NILE.JSON")));

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        std::fs::create_dir_all(dir.path().join(".nile")).expect("state dir");
        symlink(".nile/notes.md", dir.path().join("safe.md")).expect("dangling symlink");
        let out = run(&["--out", "links", "--note", "safe.md"]);
        assert!(!out.status.success());
        assert!(!dir.path().join(".nile/notes.md").exists());
        symlink("nile.json", dir.path().join("safe2.md")).expect("state symlink");
        let out = run(&["--out", "links", "--note", "safe2.md"]);
        assert!(!out.status.success());
        assert_eq!(
            std::fs::read_to_string(&project).expect("project"),
            "project"
        );
    }
}
