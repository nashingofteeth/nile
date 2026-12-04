//! The project-free pickup synthesis CLI.

use std::process::Command;

#[test]
fn coverage_becomes_a_grouped_shot_list_with_decisions_apart() {
    let dir = tempfile::tempdir().expect("temp dir");
    let coverage = dir.path().join("coverage.json");
    std::fs::write(
        &coverage,
        r#"{"items":{
          "tools.cutting":{"id":"tools.cutting","title":"Cutting felt","section":"Tools & Materials","expect":"cut felt","status":"missing","reasons":["not covered"],"hits":[]},
          "skills.template":{"id":"skills.template","title":"Cut out a template","section":"Skills","expect":"cut a template","status":"decision","reasons":["decided"],"hits":[],
            "stepResult":{"status":"decision","met":[],"missing":[],"dropped":[{"step":"cut","label":"cut out the template","need":"shown","status":"dropped","quote":"cut this one"}],"inserts":[],"deferred":[],"evidence":[],"reasons":["cut out the template: the crew decided to drop it"]}}
        }}"#,
    )
    .expect("coverage");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "pickups",
            "--coverage",
            coverage.to_str().expect("utf-8"),
            "--evidence-prefix",
            "ev",
        ])
        .output()
        .expect("spawn course pickups");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["pickups"].as_array().expect("pickups").len(), 1);
    assert_eq!(report["decisions"].as_array().expect("decisions").len(), 1);
    assert_eq!(report["pickups"][0]["type"], "missing");
    assert_eq!(report["pickups"][0]["minutes"], 20);
    assert_eq!(report["pickups"][0]["sheet"], "ev/tools.cutting/sheet.jpg");
    assert_eq!(report["decisions"][0]["type"], "decision");
    assert_eq!(report["decisions"][0]["ifKept"], 5);
    assert_eq!(report["totals"]["minutes"], 20);
    assert_eq!(report["totals"]["decisionMinutes"], 5);
    assert_eq!(report["groups"][0]["setup"], "Cutting tools");
}

#[test]
fn a_bad_coverage_file_is_a_typed_error() {
    let dir = tempfile::tempdir().expect("temp dir");
    let coverage = dir.path().join("coverage.json");
    for content in [
        "null",
        "[]",
        "{\"items\":5}",
        "{\"items\":{\"tools.glue\":[]}}",
        "{\"shoots\":[]}",
    ] {
        std::fs::write(&coverage, content).expect("coverage");
        let output = Command::new(env!("CARGO_BIN_EXE_course"))
            .args(["pickups", "--coverage", coverage.to_str().expect("utf-8")])
            .output()
            .expect("spawn course pickups");
        assert!(!output.status.success(), "{content}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("coverage"),
            "{content}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn an_empty_evidence_prefix_writes_no_sheet() {
    let dir = tempfile::tempdir().expect("temp dir");
    let coverage = dir.path().join("coverage.json");
    std::fs::write(
        &coverage,
        r#"{"items":{"tools.cutting":{"id":"tools.cutting","title":"Cutting felt","section":"Tools & Materials","expect":"cut felt","status":"missing","reasons":["not covered"],"hits":[]}}}"#,
    )
    .expect("coverage");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "pickups",
            "--coverage",
            coverage.to_str().expect("utf-8"),
            "--evidence-prefix=",
        ])
        .output()
        .expect("spawn course pickups");
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["pickups"][0]["sheet"], serde_json::Value::Null);
}

#[test]
fn output_shape_matches_the_reference_optionals() {
    let dir = tempfile::tempdir().expect("temp dir");
    let coverage = dir.path().join("coverage.json");
    std::fs::write(
        &coverage,
        r#"{"items":{"tools.cutting":{"id":"tools.cutting","title":"Cutting felt","section":"Tools & Materials","expect":"cut felt","status":"missing","reasons":["not covered"],"hits":[{"shoot":"s1","start":5,"quote":"q","kind":"teach","confidence":0.8}]}}}"#,
    )
    .expect("coverage");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args(["pickups", "--coverage", coverage.to_str().expect("utf-8")])
        .output()
        .expect("spawn course pickups");
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["pickups"][0]["brief"], serde_json::Value::Null);
    let evidence = &report["pickups"][0]["evidence"][0];
    assert_eq!(evidence["kind"], "teach");
    assert!(evidence.get("end").is_none(), "{evidence}");
    assert!(evidence.get("step").is_none(), "{evidence}");
}

#[test]
fn the_pickup_list_renders_markdown_from_coverage() {
    let dir = tempfile::tempdir().expect("temp dir");
    let coverage = dir.path().join("coverage.json");
    std::fs::write(
        &coverage,
        r#"{"items":{"tools.cutting":{"id":"tools.cutting","title":"Cutting felt","section":"Tools & Materials","expect":"cut felt","status":"missing","reasons":["not covered"],"hits":[]}}}"#,
    )
    .expect("coverage");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "pickup-list",
            "--coverage",
            coverage.to_str().expect("utf-8"),
            "--evidence-prefix",
            "ev",
        ])
        .output()
        .expect("spawn course pickup-list");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    let markdown = report["markdown"].as_str().expect("markdown");
    assert!(markdown.starts_with("# Felt Foundations — pickup shoot list"));
    assert!(markdown.contains("Total: **1 pickup(s), ~20 min** — P1 ~20 min, optional P2 ~0 min."));
    assert!(markdown.contains("### Cutting tools (20 min)"));
    assert!(markdown.contains("- [ ] **P1 · Shoot lesson — Cutting felt** (20 min)"));
    assert!(markdown.contains("  - match: [reference sheet](ev/tools.cutting/sheet.jpg)"));
    assert!(markdown.contains("## Capture notes"));
}

#[test]
fn the_pickup_list_links_the_default_evidence_sheet() {
    let dir = tempfile::tempdir().expect("temp dir");
    let coverage = dir.path().join("coverage.json");
    std::fs::write(
        &coverage,
        r#"{"items":{"tools.cutting":{"id":"tools.cutting","title":"Cutting felt","section":"Tools & Materials","expect":"cut felt","status":"missing","reasons":["not covered"],"hits":[]}}}"#,
    )
    .expect("coverage");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "pickup-list",
            "--coverage",
            coverage.to_str().expect("utf-8"),
        ])
        .output()
        .expect("spawn course pickup-list");
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert!(
        report["markdown"]
            .as_str()
            .expect("markdown")
            .contains("  - match: [reference sheet](evidence/tools.cutting/sheet.jpg)")
    );
}

#[test]
fn a_missing_coverage_names_pickup_list() {
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args(["pickup-list"])
        .output()
        .expect("spawn course pickup-list");
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("pickup-list"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
