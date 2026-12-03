//! The project-free note publish CLI.

use std::process::Command;

#[test]
fn publishing_preserves_the_human_note_and_replaces_only_the_block() {
    let dir = tempfile::tempdir().expect("temp dir");
    let existing = dir.path().join("results.md");
    std::fs::write(
        &existing,
        "---\ntitle: My course\n---\n\n## My notes\n\nKeep this line.\n",
    )
    .expect("existing");
    let generated = dir.path().join("generated.md");
    std::fs::write(&generated, "# Course report\n\n## Summary\n- old\n").expect("generated");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "note",
            "--existing",
            existing.to_str().expect("utf-8"),
            "--generated",
            generated.to_str().expect("utf-8"),
        ])
        .output()
        .expect("spawn course note");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let first: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(first["created"], true);
    let text = first["text"].as_str().expect("text");
    assert!(text.starts_with("---\ntitle: My course\n---\n"));
    assert!(text.contains("Keep this line."));
    assert!(text.contains("<!-- clipgen:begin -->\n## Summary\n- old\n<!-- clipgen:end -->"));
    assert!(!text.contains("# Course report"));

    std::fs::write(&existing, format!("{text}\nMy commentary below.\n")).expect("existing");
    std::fs::write(&generated, "# Course report\n\n## Summary\n- new\n").expect("generated");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "note",
            "--existing",
            existing.to_str().expect("utf-8"),
            "--generated",
            generated.to_str().expect("utf-8"),
        ])
        .output()
        .expect("spawn course note");
    assert!(output.status.success());
    let second: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(second["created"], false);
    let text = second["text"].as_str().expect("text");
    assert!(text.contains("Keep this line."));
    assert!(text.contains("My commentary below."));
    assert!(text.contains("- new"));
    assert!(!text.contains("- old"));
    assert_eq!(text.matches("<!-- clipgen:begin -->").count(), 1);
}

#[test]
fn a_new_note_is_created_and_custom_markers_work() {
    let dir = tempfile::tempdir().expect("temp dir");
    let existing = dir.path().join("missing.md");
    let generated = dir.path().join("generated.md");
    std::fs::write(&generated, "body\n").expect("generated");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "note",
            "--existing",
            existing.to_str().expect("utf-8"),
            "--generated",
            generated.to_str().expect("utf-8"),
            "--begin",
            "[begin]",
            "--end",
            "[end]",
        ])
        .output()
        .expect("spawn course note");
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["created"], true);
    assert_eq!(report["text"], "[begin]\nbody\n[end]\n");
    assert!(!existing.exists());
}
