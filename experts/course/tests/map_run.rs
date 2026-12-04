//! The project-free map runner with a fixture model.

use std::process::Command;

fn write_transcript(dir: &std::path::Path) -> std::path::PathBuf {
    let path = dir.join("transcript.json");
    std::fs::write(
        &path,
        r#"{"s1":[{"start":0.0,"end":10.0,"text":"This is 100% wool felt."},{"start":10.0,"end":20.0,"text":"It does not fray when cut."}]}"#,
    )
    .expect("transcript");
    path
}

#[test]
fn a_fixture_answer_becomes_coverage_and_is_cached() {
    let dir = tempfile::tempdir().expect("temp dir");
    let transcript = write_transcript(dir.path());
    let fixture = dir.path().join("fixture.json");
    std::fs::write(
        &fixture,
        r#"{"chunks":[{"answer":{"hits":[{"item":"tools.felt-types","start":0,"end":10,"quote":"100% wool felt","kind":"demo","confidence":0.9}],"signals":[]}}]}"#,
    )
    .expect("fixture");
    let cache = dir.path().join("cache");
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
            fixture.to_str().expect("utf-8"),
            "--cache",
            cache.to_str().expect("utf-8"),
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
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["chunks"], 1);
    assert_eq!(report["cached"], 0);
    assert_eq!(report["errors"], serde_json::json!([]));
    assert_eq!(report["items"]["tools.felt-types"]["status"], "covered");
    assert_eq!(report["items"]["tools.felt-types"]["hits"][0]["chunk"], 0);
    assert_eq!(report["counts"]["covered"], 1);
    assert!(cache.join("s1").is_dir());

    std::fs::write(&fixture, r#"{"chunks":[]}"#).expect("empty fixture");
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
            fixture.to_str().expect("utf-8"),
            "--cache",
            cache.to_str().expect("utf-8"),
            "--duration",
            "600",
        ])
        .output()
        .expect("spawn course map");
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["cached"], 1);
    assert_eq!(report["errors"], serde_json::json!([]));
    assert_eq!(report["items"]["tools.felt-types"]["status"], "covered");
}

#[test]
fn dry_run_sizes_the_job_without_a_model_call() {
    let dir = tempfile::tempdir().expect("temp dir");
    let transcript = write_transcript(dir.path());
    let fixture = dir.path().join("fixture.json");
    std::fs::write(&fixture, r#"{"chunks":[]}"#).expect("fixture");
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
            fixture.to_str().expect("utf-8"),
            "--cache",
            dir.path().join("cache").to_str().expect("utf-8"),
            "--dry-run",
        ])
        .output()
        .expect("spawn course map");
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["dryRun"], true);
    assert_eq!(report["chunks"], 1);
    assert!(report["chars"].as_u64().expect("chars") > 0);
    assert!(report.get("items").is_none());
}

#[test]
fn a_missing_fixture_reply_is_a_visible_chunk_error() {
    let dir = tempfile::tempdir().expect("temp dir");
    let transcript = write_transcript(dir.path());
    let fixture = dir.path().join("fixture.json");
    std::fs::write(&fixture, r#"{"chunks":[]}"#).expect("fixture");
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
            fixture.to_str().expect("utf-8"),
            "--cache",
            dir.path().join("cache").to_str().expect("utf-8"),
        ])
        .output()
        .expect("spawn course map");
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["errors"].as_array().expect("errors").len(), 1);
    assert_eq!(report["errors"][0]["chunk"], 0);
    assert_eq!(report["items"]["tools.felt-types"]["status"], "missing");
}

#[test]
fn fixture_miner_requires_a_fixture_file() {
    let dir = tempfile::tempdir().expect("temp dir");
    let transcript = write_transcript(dir.path());
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "map",
            "--shoot",
            "s1",
            "--transcript",
            transcript.to_str().expect("utf-8"),
            "--miner",
            "fixture",
        ])
        .output()
        .expect("spawn course map");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--fixture"));
}
