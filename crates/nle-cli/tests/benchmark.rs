//! The public 2-cam benchmark harness: the gate runs the real script on the
//! checked-in fixture and checks both the all-pass report and an explained
//! failure. No model or network is involved.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root")
}

fn run_benchmark(tasks: Option<&Path>) -> std::process::Output {
    let mut command = Command::new("python3");
    command
        .arg(repo_root().join("scripts/benchmark.py"))
        .arg("--nile")
        .arg(env!("CARGO_BIN_EXE_nile"));
    if let Some(tasks) = tasks {
        command.arg("--tasks").arg(tasks);
    }
    command.output().expect("spawn scripts/benchmark.py")
}

fn report(output: &std::process::Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "benchmark printed invalid JSON ({error}):\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

#[test]
fn the_public_benchmark_passes_on_the_2_cam_fixture() {
    let output = run_benchmark(None);
    assert!(
        output.status.success(),
        "benchmark should pass:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let report = report(&output);
    assert_eq!(report["schema"], "nile.benchmark/1");
    assert_eq!(report["fixture"], "2-cam show");
    let tasks = report["tasks"].as_array().expect("tasks");
    let ids: Vec<&str> = tasks
        .iter()
        .map(|task| task["id"].as_str().expect("task id"))
        .collect();
    assert_eq!(ids, ["split_beats", "tighten_opener", "fractional_cuts"]);
    for task in tasks {
        assert_eq!(task["passed"], true, "{task}");
        assert_eq!(task["score"], 1.0, "{task}");
        let checks = task["checks"].as_array().expect("checks");
        assert!(checks.iter().any(|item| item["dimension"] == "invariant"));
        assert!(checks.iter().any(|item| item["dimension"] == "perception"));
        assert!(checks.iter().all(|item| item["passed"] == true));
    }
    let summary = &report["summary"];
    assert_eq!(summary["passed"], true, "{summary}");
    assert_eq!(summary["tasks"], 3);
    assert_eq!(summary["tasks_passed"], 3);
    assert_eq!(summary["score"], 1.0);
    for dimension in ["invariants", "perception"] {
        let bucket = &summary[dimension];
        let total = bucket["total"].as_u64().expect("dimension total");
        let passed = bucket["passed"].as_u64().expect("dimension passed");
        assert!(total > 0, "{dimension}: {bucket}");
        assert_eq!(passed, total, "{dimension}: {bucket}");
        assert_eq!(bucket["score"], 1.0, "{dimension}: {bucket}");
    }
}

#[test]
fn the_public_benchmark_explains_a_failed_check() {
    let source = repo_root().join("scripts/fixtures/benchmark.json");
    let mut spec: Value =
        serde_json::from_str(&std::fs::read_to_string(source).expect("benchmark fixture"))
            .expect("fixture JSON");
    spec["tasks"][0]["checks"]["sheet"]["frames"][0] = Value::from(1);
    let dir = tempfile::tempdir().expect("tempdir");
    let tasks = dir.path().join("broken-benchmark.json");
    std::fs::write(&tasks, serde_json::to_vec_pretty(&spec).expect("json"))
        .expect("write broken fixture");

    let output = run_benchmark(Some(&tasks));
    assert_eq!(output.status.code(), Some(1), "failed checks exit 1");
    let report = report(&output);
    assert_eq!(report["summary"]["passed"], false);
    let first = &report["tasks"][0];
    assert_eq!(first["passed"], false);
    let failed: Vec<&Value> = first["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .filter(|item| item["passed"] == false)
        .collect();
    assert_eq!(failed.len(), 1, "{first}");
    assert_eq!(failed[0]["name"], "look_sheet");
    assert!(
        failed[0]["detail"]
            .as_str()
            .is_some_and(|detail| detail.contains("frames") && detail.contains("expected")),
        "{failed:?}"
    );
    assert_eq!(report["summary"]["tasks_passed"], 2);
    assert_eq!(report["summary"]["invariants"]["passed"], 15);
    assert_eq!(report["summary"]["perception"]["passed"], 8);
}
