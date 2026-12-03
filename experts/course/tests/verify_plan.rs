//! The project-free visual sampling plan CLI.

use std::process::Command;

#[test]
fn shown_steps_win_and_the_signature_is_stable() {
    let dir = tempfile::tempdir().expect("temp dir");
    let coverage = dir.path().join("coverage.json");
    std::fs::write(
        &coverage,
        r#"{"items":{
          "skills.template":{
            "steps":[{"step":"cut","status":"shown","shoot":"s1","start":100,"end":110}],
            "hits":[{"shoot":"s1","start":100,"end":110,"kind":"mention","confidence":0.9}]},
          "stitch.back":{"steps":[],"hits":[]}
        }}"#,
    )
    .expect("coverage");
    let durations = dir.path().join("durations.json");
    std::fs::write(&durations, r#"{"s1":1000}"#).expect("durations");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "verify-plan",
            "--coverage",
            coverage.to_str().expect("utf-8"),
            "--durations",
            durations.to_str().expect("utf-8"),
        ])
        .output()
        .expect("spawn course verify-plan");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    let template = &report["items"]["skills.template"];
    assert_eq!(template["candidates"], 2);
    assert_eq!(template["signature"], "s1@90-120");
    let windows = template["windows"].as_array().expect("windows");
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0]["start"], 90.0);
    assert_eq!(windows[0]["end"], 120.0);
    assert_eq!(windows[0]["hits"][0]["kind"], "step");
    assert_eq!(
        report["items"]["stitch.back"]["signature"],
        serde_json::Value::String(String::new())
    );
}

#[test]
fn a_bad_coverage_file_is_a_typed_error() {
    let dir = tempfile::tempdir().expect("temp dir");
    let coverage = dir.path().join("coverage.json");
    for content in ["null", "[]", "{\"items\":5}"] {
        std::fs::write(&coverage, content).expect("coverage");
        let output = Command::new(env!("CARGO_BIN_EXE_course"))
            .args([
                "verify-plan",
                "--coverage",
                coverage.to_str().expect("utf-8"),
            ])
            .output()
            .expect("spawn course verify-plan");
        assert!(!output.status.success(), "{content}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("coverage"),
            "{content}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn durations_clamp_windows_and_tiny_windows_are_dropped() {
    let dir = tempfile::tempdir().expect("temp dir");
    let coverage = dir.path().join("coverage.json");
    std::fs::write(
        &coverage,
        r#"{"items":{"x":{"steps":[{"step":"cut","status":"shown","shoot":"a","start":100,"end":110}],"hits":[]}}}"#,
    )
    .expect("coverage");
    let durations = dir.path().join("durations.json");
    std::fs::write(&durations, r#"{"a":105}"#).expect("durations");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "verify-plan",
            "--coverage",
            coverage.to_str().expect("utf-8"),
            "--durations",
            durations.to_str().expect("utf-8"),
            "--pad",
            "10",
        ])
        .output()
        .expect("spawn course verify-plan");
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["items"]["x"]["windows"][0]["start"], 90.0);
    assert_eq!(report["items"]["x"]["windows"][0]["end"], 105.0);

    std::fs::write(
        &coverage,
        r#"{"items":{"x":{"steps":[{"step":"cut","status":"shown","shoot":"a","start":100,"end":100.5}],"hits":[]}}}"#,
    )
    .expect("coverage");
    std::fs::write(&durations, "{}").expect("durations");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "verify-plan",
            "--coverage",
            coverage.to_str().expect("utf-8"),
            "--durations",
            durations.to_str().expect("utf-8"),
            "--pad",
            "0",
        ])
        .output()
        .expect("spawn course verify-plan");
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert!(
        report["items"]["x"]["windows"]
            .as_array()
            .expect("windows")
            .is_empty()
    );
}
