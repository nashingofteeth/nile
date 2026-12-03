//! The project-free verdict sanitation CLI.

use std::process::Command;

#[test]
fn verdicts_are_grounded_and_classified() {
    let dir = tempfile::tempdir().expect("temp dir");
    let note = dir.path().join("outline.md");
    std::fs::write(&note, "Skills\n- freezer paper template\n").expect("note");
    let transcript = dir.path().join("transcript.json");
    std::fs::write(
        &transcript,
        r#"{"s1":[{"start":100.0,"end":105.0,"text":"Now I am going to iron the freezer paper onto the felt."}]}"#,
    )
    .expect("transcript");
    let verdicts = dir.path().join("verdicts.json");
    std::fs::write(
        &verdicts,
        r#"{"steps":[{"step":"freezer","status":"shown","shoot":"s1","start":100,"quote":"iron the freezer paper onto the felt"}]}"#,
    )
    .expect("verdicts");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "verdicts",
            "--note",
            note.to_str().expect("utf-8"),
            "--item",
            "skills.template",
            "--transcript",
            transcript.to_str().expect("utf-8"),
            "--verdicts",
            verdicts.to_str().expect("utf-8"),
        ])
        .output()
        .expect("spawn course verdicts");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["item"], "skills.template");
    assert_eq!(report["verdicts"][2]["step"], "freezer");
    assert_eq!(report["verdicts"][2]["status"], "shown");
    assert_eq!(report["result"]["status"], "partial");
    assert_eq!(report["result"]["met"], serde_json::json!(["freezer"]));
    assert!(
        report["result"]["reasons"][0]
            .as_str()
            .expect("reason")
            .contains("not covered")
    );
}

#[test]
fn a_verdicts_object_without_steps_is_all_absent() {
    let dir = tempfile::tempdir().expect("temp dir");
    let transcript = dir.path().join("transcript.json");
    std::fs::write(&transcript, "{}").expect("transcript");
    let verdicts = dir.path().join("verdicts.json");
    std::fs::write(&verdicts, r#"{"oops":1}"#).expect("verdicts");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "verdicts",
            "--item",
            "skills.template",
            "--transcript",
            transcript.to_str().expect("utf-8"),
            "--verdicts",
            verdicts.to_str().expect("utf-8"),
        ])
        .output()
        .expect("spawn course verdicts");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["result"]["status"], "missing");
    for verdict in report["verdicts"].as_array().expect("verdicts") {
        assert_eq!(verdict["assessed"], false);
        assert!(verdict.get("start").is_some_and(serde_json::Value::is_null));
        assert!(verdict.get("shoot").is_some_and(serde_json::Value::is_null));
    }
}

#[test]
fn non_object_step_elements_are_ignored() {
    let dir = tempfile::tempdir().expect("temp dir");
    let transcript = dir.path().join("transcript.json");
    std::fs::write(&transcript, "{}").expect("transcript");
    for content in [
        r#"{"steps":[null]}"#,
        r#"{"steps":["freezer"]}"#,
        r#"{"steps":[1]}"#,
        "[null]",
    ] {
        let verdicts = dir.path().join("verdicts.json");
        std::fs::write(&verdicts, content).expect("verdicts");
        let output = Command::new(env!("CARGO_BIN_EXE_course"))
            .args([
                "verdicts",
                "--item",
                "skills.template",
                "--transcript",
                transcript.to_str().expect("utf-8"),
                "--verdicts",
                verdicts.to_str().expect("utf-8"),
            ])
            .output()
            .expect("spawn course verdicts");
        assert!(
            output.status.success(),
            "{content}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
        assert_eq!(report["result"]["status"], "missing", "{content}");
        assert!(
            report["verdicts"]
                .as_array()
                .expect("verdicts")
                .iter()
                .all(|verdict| verdict["assessed"] == false),
            "{content}"
        );
    }
}
