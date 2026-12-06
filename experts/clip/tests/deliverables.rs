//! `clipgen deliverables`: report renders and collect a clean folder.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

fn manifest() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("expert.json")
}

fn run(show: &common::Show, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_clipgen"))
        .current_dir(show.root())
        .args(args)
        .args([
            "--project",
            show.root().to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
        ])
        .env("NILE_BIN", common::nile_bin())
        .output()
        .expect("spawn clipgen deliverables")
}

#[test]
fn deliverables_reports_collects_and_prunes() {
    let show = common::Show::new();
    let root = show.root();
    let reports = root.join("experts/clip/reports");
    std::fs::create_dir_all(&reports).expect("reports");
    let output = root.join("experts/clip/deliverables/intent-1.mp4");
    std::fs::create_dir_all(output.parent().expect("deliverables")).expect("deliverables");
    std::fs::write(&output, b"render").expect("output");
    std::fs::write(
        reports.join("intent-1.json"),
        serde_json::json!({
            "intent": 1,
            "output": output.display().to_string(),
            "sequence": 7,
        })
        .to_string(),
    )
    .expect("report");
    std::fs::write(reports.join("summary.json"), "{}").expect("non-report json");
    let clean = root.join("experts/clip/clean");
    std::fs::create_dir_all(&clean).expect("clean");
    std::fs::write(clean.join("intent-old.mp4"), b"stale").expect("stale");
    std::fs::write(clean.join("handmade.mp4"), b"keep").expect("handmade");

    let out = run(&show, &["deliverables", "--out", "clean", "--prune"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(report["dir"], "clean");
    assert_eq!(report["clips"][0]["intent"], 1);
    assert_eq!(report["clips"][0]["sequence"], 7);
    assert_eq!(report["clips"][0]["exists"], true);
    assert_eq!(report["clips"][0]["bytes"], 6);
    assert_eq!(report["copied"], serde_json::json!(["intent-1.mp4"]));
    assert_eq!(report["pruned"], serde_json::json!(["intent-old.mp4"]));
    assert_eq!(
        std::fs::read(clean.join("intent-1.mp4")).expect("collected"),
        b"render"
    );
    assert!(!clean.join("intent-old.mp4").exists());
    assert!(
        clean.join("handmade.mp4").exists(),
        "only intent-owned files are pruned"
    );
}

#[test]
fn a_report_outside_the_workspace_is_refused() {
    let show = common::Show::new();
    let root = show.root();
    let outside = tempfile::tempdir().expect("outside");
    let output = outside.path().join("intent-9.mp4");
    std::fs::write(&output, b"escape").expect("outside output");
    let reports = root.join("experts/clip/reports");
    std::fs::create_dir_all(&reports).expect("reports");
    std::fs::write(
        reports.join("intent-9.json"),
        serde_json::json!({
            "intent": 9,
            "output": output.display().to_string(),
            "sequence": 1,
        })
        .to_string(),
    )
    .expect("report");

    let out = run(&show, &["deliverables", "--out", "clean"]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("inside the expert workspace"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
