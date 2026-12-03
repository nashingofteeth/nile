//! The project-free classification CLI.

use std::process::Command;

#[test]
fn classification_folds_in_visual_and_step_verdicts() {
    let dir = tempfile::tempdir().expect("temp dir");
    let note = dir.path().join("outline.md");
    std::fs::write(&note, "Skills\n- freezer paper template\n").expect("note");
    let transcript = dir.path().join("transcript.json");
    std::fs::write(
        &transcript,
        r#"{"s1":[{"start":100.0,"end":105.0,"text":"Now I am going to iron the freezer paper onto the felt."}]}"#,
    )
    .expect("transcript");
    let evidence = dir.path().join("evidence.json");
    std::fs::write(
        &evidence,
        r#"{"items":{"skills.template":{"hits":[{"shoot":"s1","start":100.0,"end":105.0,"kind":"teach","confidence":0.9,"clarity":"clear"}]}}}"#,
    )
    .expect("evidence");
    let base = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "classify",
            "--note",
            note.to_str().expect("utf-8"),
            "--item",
            "skills.template",
            "--evidence",
            evidence.to_str().expect("utf-8"),
        ])
        .output()
        .expect("spawn course classify");
    assert!(
        base.status.success(),
        "{}",
        String::from_utf8_lossy(&base.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&base.stdout).expect("json");
    assert_eq!(report["classification"]["status"], "talk-only");
    assert_eq!(report["classification"]["underlying"], "talk-only");

    let verdicts = dir.path().join("verdicts.json");
    std::fs::write(
        &verdicts,
        r#"{"steps":[{"step":"freezer","status":"shown","shoot":"s1","start":100,"quote":"iron the freezer paper onto the felt"}]}"#,
    )
    .expect("verdicts");
    let visual = dir.path().join("visual.json");
    std::fs::write(&visual, r#"{"verdict":"static"}"#).expect("visual");
    let folded = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "classify",
            "--note",
            note.to_str().expect("utf-8"),
            "--item",
            "skills.template",
            "--evidence",
            evidence.to_str().expect("utf-8"),
            "--transcript",
            transcript.to_str().expect("utf-8"),
            "--verdicts",
            verdicts.to_str().expect("utf-8"),
            "--visual",
            visual.to_str().expect("utf-8"),
        ])
        .output()
        .expect("spawn course classify");
    assert!(
        folded.status.success(),
        "{}",
        String::from_utf8_lossy(&folded.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&folded.stdout).expect("json");
    assert_eq!(report["classification"]["status"], "partial");
    assert_eq!(report["classification"]["stepResult"]["status"], "partial");
    assert_eq!(report["classification"]["steps"][2]["status"], "shown");
    assert!(
        report["classification"]["flags"]
            .as_array()
            .expect("flags")
            .iter()
            .any(|flag| flag == "check-visual")
    );
    assert!(
        !report["classification"]["flags"]
            .as_array()
            .expect("flags")
            .iter()
            .any(|flag| flag == "talk-only")
    );
}

#[test]
fn classify_needs_transcript_with_verdicts() {
    let dir = tempfile::tempdir().expect("temp dir");
    let evidence = dir.path().join("evidence.json");
    std::fs::write(&evidence, "{}").expect("evidence");
    let verdicts = dir.path().join("verdicts.json");
    std::fs::write(&verdicts, "[]").expect("verdicts");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "classify",
            "--item",
            "skills.template",
            "--evidence",
            evidence.to_str().expect("utf-8"),
            "--verdicts",
            verdicts.to_str().expect("utf-8"),
        ])
        .output()
        .expect("spawn course classify");
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("together"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn unusable_visual_survives_the_step_pass() {
    let dir = tempfile::tempdir().expect("temp dir");
    let note = dir.path().join("outline.md");
    std::fs::write(&note, "Skills\n- freezer paper template\n").expect("note");
    let transcript = dir.path().join("transcript.json");
    std::fs::write(
        &transcript,
        r#"{"s1":[{"start":100.0,"end":105.0,"text":"Now I am going to iron the freezer paper onto the felt."}]}"#,
    )
    .expect("transcript");
    let evidence = dir.path().join("evidence.json");
    std::fs::write(
        &evidence,
        r#"{"hits":[{"shoot":"s1","start":100.0,"end":105.0,"kind":"demo","confidence":0.9,"clarity":"clear"}]}"#,
    )
    .expect("evidence");
    let verdicts = dir.path().join("verdicts.json");
    std::fs::write(
        &verdicts,
        r#"{"steps":[{"step":"freezer","status":"shown","shoot":"s1","start":100,"quote":"iron the freezer paper onto the felt"}]}"#,
    )
    .expect("verdicts");
    let visual = dir.path().join("visual.json");
    std::fs::write(&visual, r#"{"verdict":"unusable"}"#).expect("visual");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "classify",
            "--note",
            note.to_str().expect("utf-8"),
            "--item",
            "skills.template",
            "--evidence",
            evidence.to_str().expect("utf-8"),
            "--transcript",
            transcript.to_str().expect("utf-8"),
            "--verdicts",
            verdicts.to_str().expect("utf-8"),
            "--visual",
            visual.to_str().expect("utf-8"),
        ])
        .output()
        .expect("spawn course classify");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["classification"]["status"], "unusable");
    assert!(
        report["classification"]["reasons"]
            .as_array()
            .expect("reasons")
            .iter()
            .any(|reason| reason
                .as_str()
                .expect("reason")
                .contains("black on the work cams"))
    );
}
