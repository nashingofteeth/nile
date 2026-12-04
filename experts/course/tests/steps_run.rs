//! The project-free step pass with a fixture model.

use std::process::Command;

fn transcript(dir: &std::path::Path) -> std::path::PathBuf {
    let path = dir.join("transcript.json");
    std::fs::write(
        &path,
        r#"{"s1":[{"start":100.0,"end":110.0,"text":"Cut the template, clip it, then iron the freezer paper."},{"start":500.0,"end":510.0,"text":"Here is a DMC floss skein."}]}"#,
    )
    .expect("transcript");
    path
}

#[test]
fn a_step_answer_updates_coverage_and_is_cached() {
    let dir = tempfile::tempdir().expect("temp dir");
    let transcript = transcript(dir.path());
    let map_fixture = dir.path().join("map.json");
    std::fs::write(
        &map_fixture,
        r#"{"chunks":[{"answer":{"hits":[{"item":"skills.template","start":100,"end":110,"quote":"cut the template and iron the freezer paper","kind":"teach","confidence":0.9,"clarity":"clear"}],"signals":[]}}]}"#,
    )
    .expect("map fixture");
    let coverage = dir.path().join("coverage.json");
    let map_cache = dir.path().join("map-cache");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "map",
            "--shoot",
            "s1",
            "--transcript",
            transcript.to_str().expect("utf-8"),
            "--miner",
            "fixture",
            "--fixture",
            map_fixture.to_str().expect("utf-8"),
            "--cache",
            map_cache.to_str().expect("utf-8"),
            "--duration",
            "600",
        ])
        .output()
        .expect("spawn course map");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    std::fs::write(&coverage, &output.stdout).expect("coverage");

    let step_fixture = dir.path().join("steps.json");
    let mut chunks = vec![serde_json::json!({"answer": {"steps": []}}); 16];
    chunks[15] = serde_json::json!({"answer": {"steps": [
        {"step":"cut","status":"shown","shoot":"s1","start":100,"quote":"cut the template"},
        {"step":"clips","status":"shown","shoot":"s1","start":100,"quote":"clip it"},
        {"step":"freezer","status":"shown","shoot":"s1","start":100,"quote":"iron the freezer paper"}
    ]}});
    std::fs::write(
        &step_fixture,
        serde_json::json!({"chunks": chunks}).to_string(),
    )
    .expect("step fixture");
    let step_cache = dir.path().join("step-cache");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "steps-run",
            "--coverage",
            coverage.to_str().expect("utf-8"),
            "--transcript",
            transcript.to_str().expect("utf-8"),
            "--miner",
            "fixture",
            "--fixture",
            step_fixture.to_str().expect("utf-8"),
            "--cache",
            step_cache.to_str().expect("utf-8"),
        ])
        .output()
        .expect("spawn steps-run");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    let item = &report["items"]["skills.template"];
    assert_eq!(item["status"], "covered");
    assert_eq!(item["steps"].as_array().expect("steps").len(), 3);
    assert_eq!(item["stepResult"]["status"], "covered");
    assert_eq!(report["counts"]["covered"], 1);
    assert_eq!(report["stepErrors"], serde_json::json!([]));
    assert_eq!(report["cached"], 0);

    std::fs::write(&step_fixture, r#"{"chunks":[]}"#).expect("empty fixture");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "steps-run",
            "--coverage",
            coverage.to_str().expect("utf-8"),
            "--transcript",
            transcript.to_str().expect("utf-8"),
            "--miner",
            "fixture",
            "--fixture",
            step_fixture.to_str().expect("utf-8"),
            "--cache",
            step_cache.to_str().expect("utf-8"),
        ])
        .output()
        .expect("spawn steps-run");
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert!(report["cached"].as_u64().expect("cached") >= 1);
    assert_eq!(report["cached"], report["prompts"]);
    assert_eq!(report["items"]["skills.template"]["status"], "covered");
}

#[test]
fn dry_run_sizes_the_step_pass_without_a_call() {
    let dir = tempfile::tempdir().expect("temp dir");
    let transcript = transcript(dir.path());
    let coverage = dir.path().join("coverage.json");
    std::fs::write(
        &coverage,
        r#"{"items":{"skills.template":{"id":"skills.template","title":"Cut out a template","section":"Skills","expect":"cut a template","status":"talk-only","underlying":"talk-only","spoken":true,"demo":false,"clarity":"clear","flags":[],"reasons":[],"hits":[{"shoot":"s1","start":100,"end":110,"kind":"teach","confidence":0.9,"quote":"cut the template"}],"flubs":[],"signals":[],"hasClearTeach":true,"hasTeach":true,"demoStyle":"hands","delivery":{"needsRerecord":false,"clearFumbled":false,"unclearTeach":[],"flubs":[]}}}}"#,
    )
    .expect("coverage");
    let fixture = dir.path().join("steps.json");
    std::fs::write(&fixture, r#"{"chunks":[]}"#).expect("fixture");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "steps-run",
            "--coverage",
            coverage.to_str().expect("utf-8"),
            "--transcript",
            transcript.to_str().expect("utf-8"),
            "--miner",
            "fixture",
            "--fixture",
            fixture.to_str().expect("utf-8"),
            "--cache",
            dir.path().join("cache").to_str().expect("utf-8"),
            "--dry-run",
        ])
        .output()
        .expect("spawn steps-run");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["dryRun"], true);
    assert_eq!(report["prompts"], 1);
    assert!(report["chars"].as_u64().expect("chars") > 0);
    assert!(report.get("items").is_none());
}

#[test]
fn steps_run_needs_a_fixture_for_the_fixture_miner() {
    let dir = tempfile::tempdir().expect("temp dir");
    let transcript = transcript(dir.path());
    let coverage = dir.path().join("coverage.json");
    std::fs::write(&coverage, "{}").expect("coverage");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "steps-run",
            "--coverage",
            coverage.to_str().expect("utf-8"),
            "--transcript",
            transcript.to_str().expect("utf-8"),
            "--miner",
            "fixture",
        ])
        .output()
        .expect("spawn steps-run");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--fixture"));
}

#[test]
fn malformed_coverage_fails_before_any_step_call() {
    let dir = tempfile::tempdir().expect("temp dir");
    let transcript = transcript(dir.path());
    let coverage = dir.path().join("coverage.json");
    std::fs::write(
        &coverage,
        r#"{"items":{"skills.template":{"id":"skills.template","title":"Cut out a template","section":"Skills","expect":"cut a template","status":"talk-only","underlying":"talk-only","spoken":true,"demo":false,"clarity":"clear","flags":[],"reasons":[],"hits":[],"flubs":[],"signals":[],"hasClearTeach":false,"hasTeach":false,"demoStyle":"hands"}}}"#,
    )
    .expect("coverage");
    let fixture = dir.path().join("steps.json");
    std::fs::write(&fixture, r#"{"chunks":[]}"#).expect("fixture");
    let cache = dir.path().join("cache");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "steps-run",
            "--coverage",
            coverage.to_str().expect("utf-8"),
            "--transcript",
            transcript.to_str().expect("utf-8"),
            "--miner",
            "fixture",
            "--fixture",
            fixture.to_str().expect("utf-8"),
            "--cache",
            cache.to_str().expect("utf-8"),
        ])
        .output()
        .expect("spawn steps-run");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("delivery"));
    assert!(!cache.exists(), "no cache was written before validation");
}

#[test]
fn non_coverage_items_are_not_judged() {
    let dir = tempfile::tempdir().expect("temp dir");
    let transcript = transcript(dir.path());
    let coverage = dir.path().join("coverage.json");
    std::fs::write(
        &coverage,
        r#"{"items":{"skills.template":{"id":"skills.template","title":"Cut out a template","section":"Skills","expect":"cut a template","status":"talk-only","underlying":"talk-only","spoken":true,"demo":false,"clarity":"clear","flags":[],"reasons":[],"hits":[],"flubs":[],"signals":[],"hasClearTeach":true,"hasTeach":true,"demoStyle":"hands","delivery":{"needsRerecord":false,"clearFumbled":false,"unclearTeach":[],"flubs":[]}}}}"#,
    )
    .expect("coverage");
    let fixture = dir.path().join("steps.json");
    let mut chunks = vec![serde_json::json!({"answer": {"steps": []}}); 16];
    // tools.floss (index 1) is malformed and outside coverage; it must not run.
    chunks[1] = serde_json::json!({"answer": {"hits": []}});
    chunks[15] = serde_json::json!({"answer": {"steps": [
        {"step":"cut","status":"shown","shoot":"s1","start":100,"quote":"cut the template"}
    ]}});
    std::fs::write(&fixture, serde_json::json!({"chunks": chunks}).to_string()).expect("fixture");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "steps-run",
            "--coverage",
            coverage.to_str().expect("utf-8"),
            "--transcript",
            transcript.to_str().expect("utf-8"),
            "--miner",
            "fixture",
            "--fixture",
            fixture.to_str().expect("utf-8"),
            "--cache",
            dir.path().join("cache").to_str().expect("utf-8"),
        ])
        .output()
        .expect("spawn steps-run");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["prompts"], 1);
    assert_eq!(report["stepErrors"], serde_json::json!([]));
    assert_eq!(
        report["items"]["skills.template"]["stepResult"]["status"],
        "partial"
    );
}
