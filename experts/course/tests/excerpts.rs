//! The project-free excerpt CLI.

use std::process::Command;

#[test]
fn the_excerpts_command_builds_a_step_prompt_without_a_project() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let note = dir.path().join("outline.md");
    std::fs::write(&note, "Skills\n- freezer paper template\n").expect("note");
    let transcript = dir.path().join("transcript.json");
    std::fs::write(
        &transcript,
        r#"{"s1":[{"start":100.0,"end":105.0,"text":"Now I am going to iron the freezer paper onto the felt."}]}"#,
    )
    .expect("transcript");
    let hits = dir.path().join("hits.json");
    std::fs::write(
        &hits,
        r#"[{"shoot":"s1","start":100.0,"end":105.0,"kind":"demo","confidence":0.9}]"#,
    )
    .expect("hits");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "excerpts",
            "--note",
            note.to_str().expect("utf-8"),
            "--transcript",
            transcript.to_str().expect("utf-8"),
            "--hits",
            hits.to_str().expect("utf-8"),
            "--item",
            "skills.template",
        ])
        .output()
        .expect("spawn course excerpts");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("excerpts json");
    assert_eq!(report[0]["id"], "skills.template");
    assert!(
        report[0]["excerpts"]["text"]
            .as_str()
            .expect("text")
            .contains("iron the freezer paper")
    );
    assert!(
        report[0]["prompt"]
            .as_str()
            .expect("prompt")
            .contains("\"steps\":[")
    );
    assert!(report[0]["excerpts"]["chars"].as_u64().expect("chars") > 0);

    let unknown = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "excerpts",
            "--transcript",
            transcript.to_str().expect("utf-8"),
            "--item",
            "nope",
        ])
        .output()
        .expect("spawn course excerpts");
    assert!(!unknown.status.success());
    assert!(
        String::from_utf8_lossy(&unknown.stderr).contains("not found"),
        "{}",
        String::from_utf8_lossy(&unknown.stderr)
    );
}

#[test]
fn one_items_hits_do_not_leak_into_another_item() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let note = dir.path().join("outline.md");
    std::fs::write(&note, "Skills\n- freezer paper template\n").expect("note");
    let transcript = dir.path().join("transcript.json");
    std::fs::write(
        &transcript,
        r#"{"s1":[{"start":100.0,"end":105.0,"text":"iron the freezer paper"},{"start":900.0,"end":905.0,"text":"put the two glue bottles"}]}"#,
    )
    .expect("transcript");
    let hits = dir.path().join("hits.json");
    std::fs::write(
        &hits,
        r#"[{"shoot":"s1","start":100.0,"end":105.0,"item":"skills.template"},{"shoot":"s1","start":900.0,"end":905.0,"item":"tools.glue"}]"#,
    )
    .expect("hits");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "excerpts",
            "--note",
            note.to_str().expect("utf-8"),
            "--transcript",
            transcript.to_str().expect("utf-8"),
            "--hits",
            hits.to_str().expect("utf-8"),
            "--item",
            "skills.template",
        ])
        .output()
        .expect("spawn course excerpts");
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("excerpts json");
    let text = report[0]["excerpts"]["text"].as_str().expect("text");
    assert!(text.contains("freezer paper"), "{text}");
    assert!(!text.contains("glue bottles"), "{text}");
}
