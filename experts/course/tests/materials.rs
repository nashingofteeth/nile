//! The project-free materials report CLI.

use std::process::Command;

#[test]
fn materials_renders_sources_coverage_and_pickups() {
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
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "materials",
            "--coverage",
            coverage.to_str().expect("utf-8"),
            "--inventory",
            inventory.to_str().expect("utf-8"),
            "--verify",
            verify.to_str().expect("utf-8"),
            "--generated-at",
            "now",
        ])
        .output()
        .expect("spawn course materials");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    let markdown = report["markdown"].as_str().expect("markdown");
    assert!(markdown.starts_with("# Felt Foundations — material review & pickup plan"));
    assert!(markdown.contains("Generated now"));
    assert!(markdown.contains("## Source Material"));
    assert!(markdown.contains("| S1 | 00:01:40 | CAM1 | MIC 1 | aligned |"));
    assert!(markdown.contains("## Coverage"));
    assert!(markdown.contains(
        "| **Cutting felt** | Missing | — | — | — · [sheet](evidence/tools.cutting/sheet.jpg) |"
    ));
    assert!(markdown.contains("## Pickups"));
    assert!(markdown.contains("### Cutting tools — 1 pickup(s), ~20 min"));
    assert!(markdown.contains("## Limits"));
}

#[test]
fn materials_requires_coverage() {
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args(["materials"])
        .output()
        .expect("spawn course materials");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("materials"));
}

#[test]
fn a_flat_verify_map_is_read() {
    let dir = tempfile::tempdir().expect("temp dir");
    let coverage = dir.path().join("coverage.json");
    std::fs::write(
        &coverage,
        r#"{"items":{"tools.cutting":{"id":"tools.cutting","title":"Cutting felt","section":"Tools & Materials","expect":"cut felt","status":"missing","reasons":[],"hits":[]}}}"#,
    )
    .expect("coverage");
    let verify = dir.path().join("verify.json");
    std::fs::write(&verify, r#"{"tools.cutting":"evidence/cut.jpg"}"#).expect("verify");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "materials",
            "--coverage",
            coverage.to_str().expect("utf-8"),
            "--verify",
            verify.to_str().expect("utf-8"),
        ])
        .output()
        .expect("spawn course materials");
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert!(
        report["markdown"]
            .as_str()
            .expect("markdown")
            .contains("[sheet](evidence/cut.jpg)")
    );
}
