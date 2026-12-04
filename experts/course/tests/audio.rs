//! The project-free audio verification CLI.

use std::process::Command;

#[test]
fn clipping_inside_a_take_is_flagged() {
    let dir = tempfile::tempdir().expect("temp dir");
    let seconds = dir.path().join("seconds.json");
    std::fs::write(&seconds, "[100.2,101.9,200.0]").expect("seconds");
    let coverage = dir.path().join("coverage.json");
    std::fs::write(
        &coverage,
        r#"{"items":{"skills.template":{
            "id":"skills.template","title":"Cut out a template",
            "hits":[{"shoot":"s1","start":95,"end":110,"kind":"demo","confidence":0.9,"quote":"x"}],
            "stepResult":{"evidence":[{"shoot":"s1","start":95,"end":110,"status":"shown","label":"cut"}]}
        }}}"#,
    )
    .expect("coverage");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "audio-verify",
            "--seconds",
            seconds.to_str().expect("utf-8"),
            "--coverage",
            coverage.to_str().expect("utf-8"),
            "--shoot",
            "s1",
        ])
        .output()
        .expect("spawn course audio-verify");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["clipping"]["verdict"], "check");
    assert_eq!(report["clipping"]["seconds"], 3);
    assert_eq!(report["clipping"]["events"], 2);
    assert_eq!(report["clipping"]["inTakes"], 1);
    assert_eq!(report["inTakeEvents"][0]["take"]["item"], "skills.template");
    assert!(
        report["clipping"]["note"]
            .as_str()
            .expect("note")
            .contains("inside a lesson take")
    );
}

#[test]
fn audio_health_and_clean_clipping_are_reported() {
    let dir = tempfile::tempdir().expect("temp dir");
    let seconds = dir.path().join("seconds.json");
    std::fs::write(&seconds, "[]").expect("seconds");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "audio-verify",
            "--seconds",
            seconds.to_str().expect("utf-8"),
            "--mean-db",
            "-90",
            "--duration",
            "300",
        ])
        .output()
        .expect("spawn course audio-verify");
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["health"]["verdict"], "dead");
    assert_eq!(report["clipping"]["verdict"], "ok");
    assert_eq!(report["clipping"]["note"], "no clipping");
}

#[test]
fn coverage_and_shoot_must_come_together() {
    let dir = tempfile::tempdir().expect("temp dir");
    let seconds = dir.path().join("seconds.json");
    std::fs::write(&seconds, "[]").expect("seconds");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "audio-verify",
            "--seconds",
            seconds.to_str().expect("utf-8"),
            "--shoot",
            "s1",
        ])
        .output()
        .expect("spawn course audio-verify");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("together"));
}

#[test]
fn health_is_unmeasured_without_level_flags() {
    let dir = tempfile::tempdir().expect("temp dir");
    let seconds = dir.path().join("seconds.json");
    std::fs::write(&seconds, "[]").expect("seconds");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "audio-verify",
            "--seconds",
            seconds.to_str().expect("utf-8"),
        ])
        .output()
        .expect("spawn course audio-verify");
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert!(report["health"].is_null());

    for args in [["--duration", "300"], ["--silent-seconds", "5"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_course"))
            .args([
                "audio-verify",
                "--seconds",
                seconds.to_str().expect("utf-8"),
            ])
            .args(args)
            .output()
            .expect("spawn course audio-verify");
        assert!(output.status.success());
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
        assert!(report["health"].is_null(), "{args:?}");
    }
}

#[test]
fn hits_and_step_evidence_are_extracted_independently() {
    let dir = tempfile::tempdir().expect("temp dir");
    let seconds = dir.path().join("seconds.json");
    std::fs::write(&seconds, "[100,200]").expect("seconds");
    let coverage = dir.path().join("coverage.json");
    std::fs::write(
        &coverage,
        r#"{"items":{
          "hit":{"id":"hit","title":"Hit","hits":[{"shoot":"s1","start":95,"end":110,"kind":"demo"}],"stepResult":{"evidence":[]}},
          "step":{"id":"step","title":"Step","hits":[],"stepResult":{"evidence":[{"shoot":"s1","start":200,"status":"shown"}]}}
        }}"#,
    )
    .expect("coverage");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "audio-verify",
            "--seconds",
            seconds.to_str().expect("utf-8"),
            "--coverage",
            coverage.to_str().expect("utf-8"),
            "--shoot",
            "s1",
        ])
        .output()
        .expect("spawn course audio-verify");
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["clipping"]["inTakes"], 2);
    assert_eq!(report["inTakeEvents"][1]["take"]["item"], "step");
}

#[test]
fn a_takes_file_is_read() {
    let dir = tempfile::tempdir().expect("temp dir");
    let seconds = dir.path().join("seconds.json");
    std::fs::write(&seconds, "[100]").expect("seconds");
    let takes = dir.path().join("takes.json");
    std::fs::write(
        &takes,
        r#"[{"item":"cut","title":"Cutting felt","start":90,"end":110}]"#,
    )
    .expect("takes");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "audio-verify",
            "--seconds",
            seconds.to_str().expect("utf-8"),
            "--takes",
            takes.to_str().expect("utf-8"),
        ])
        .output()
        .expect("spawn course audio-verify");
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["clipping"]["inTakes"], 1);
    assert_eq!(report["inTakeEvents"][0]["take"]["item"], "cut");
}

#[test]
fn a_derived_take_uses_the_item_id_not_the_map_key() {
    let dir = tempfile::tempdir().expect("temp dir");
    let seconds = dir.path().join("seconds.json");
    std::fs::write(&seconds, "[100]").expect("seconds");
    let coverage = dir.path().join("coverage.json");
    std::fs::write(
        &coverage,
        r#"{"items":{"map-key":{"id":"real-id","title":"Real","hits":[{"shoot":"s1","start":95,"end":110,"kind":"demo"}],"stepResult":{"evidence":[]}}}}"#,
    )
    .expect("coverage");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "audio-verify",
            "--seconds",
            seconds.to_str().expect("utf-8"),
            "--coverage",
            coverage.to_str().expect("utf-8"),
            "--shoot",
            "s1",
        ])
        .output()
        .expect("spawn course audio-verify");
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["inTakeEvents"][0]["take"]["item"], "real-id");
}
