//! `clipgen run`: one command applies clips into sequences, no rendering.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

fn manifest() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("expert.json")
}

fn clipgen(show: &common::Show, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_clipgen"))
        .args(args)
        .args([
            "--project",
            show.root().to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
        ])
        .env("NILE_BIN", common::nile_bin())
        .output()
        .expect("spawn clipgen run")
}

#[test]
fn propose_only_stops_before_apply_and_normal_run_applies_without_render() {
    let show = common::Show::new();
    let mut context = show.open();
    show.seed(&mut context);
    drop(context);

    let out = clipgen(&show, &["run", "--propose-only", "--no-selection"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let proposed: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(proposed["run"]["status"], "proposed");
    assert_eq!(proposed["run"]["outputs"].as_array().unwrap().len(), 2);
    assert_eq!(
        proposed["run"]["evidence"].as_array().map(Vec::len),
        Some(1),
        "propose-only reviews and records the evidence bundle"
    );
    assert!(
        proposed["run"]["outputs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|o| o["sequence"].is_null() && o["state"] == "proposed")
    );
    let workspace = show.root().join("experts/clip");
    assert!(workspace.join("runs/1.json").is_file());
    assert!(
        !show.root().join(".nile/project-nile.json/jobs").exists(),
        "propose-only never submits a render job"
    );

    let out = clipgen(&show, &["run", "--no-selection"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let applied: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(applied["run"]["status"], "applied");
    let outputs = applied["run"]["outputs"].as_array().unwrap();
    assert_eq!(outputs.len(), 2);
    assert_eq!(outputs[0]["label"], "clip_01:9x16");
    assert_eq!(outputs[1]["label"], "clip_01:16x9");
    assert!(outputs[0]["sequence"].as_u64().is_some());
    assert!(outputs[1]["sequence"].as_u64().is_some());
    assert_eq!(
        applied["run"]["evidence"].as_array().map(Vec::len),
        Some(1),
        "an applied run records the reviewed evidence"
    );
    assert!(workspace.join("runs/2.json").is_file());
    assert!(
        !workspace.join("deliverables").exists() && !workspace.join("reports").exists(),
        "the clip expert no longer writes render outputs or reports"
    );
    assert!(
        !show.root().join(".nile/project-nile.json/jobs").exists(),
        "the clip expert no longer submits render jobs"
    );

    let show_json = Command::new(common::nile_bin())
        .current_dir(show.root())
        .args(["--project", "nile.json", "show", "--json"])
        .output()
        .expect("show project");
    assert!(show_json.status.success());
    let project: serde_json::Value = serde_json::from_slice(&show_json.stdout).expect("project");
    assert_eq!(project["sequences"].as_array().unwrap().len(), 3);
}

#[test]
fn run_applies_every_clip_in_a_multi_clip_selection() {
    let show = common::Show::new();
    let mut context = show.open();
    let seeded = show.seed(&mut context);
    let selection = serde_json::json!({
        "schema": "clip.selection/3",
        "prompt": "two tips",
        "prompt_hash": "0000000000000000",
        "asset": seeded.asset,
        "asset_name": "cam_a.mp4",
        "transcript_hash": seeded.hash,
        "models": {"miner": "fixture", "reviewer": "off"},
        "constraints": {
            "max_clips": 2,
            "min_dur": "4/1",
            "max_dur": "60/1",
            "pad": "0/1",
            "composite": false
        },
        "chunks": 1,
        "failed_chunks": [],
        "clips": [
            {
                "id": "clip_01",
                "start": "0/1",
                "end": "2/1",
                "quote": "first take",
                "reason": "first pick",
                "score": 2.0,
                "approved": false
            },
            {
                "id": "clip_02",
                "start": "2/1",
                "end": "4/1",
                "quote": "second take is better",
                "reason": "second pick",
                "score": 1.0,
                "approved": false
            }
        ]
    });
    let bytes = serde_json::to_vec_pretty(&selection).expect("json");
    context
        .artifacts()
        .put("selection", "selections/selection.json", &bytes)
        .expect("write selection");
    let summary = clip_expert::run(
        &mut context,
        &clip_expert::RunOptions {
            prompt: "two tips".into(),
            propose_only: false,
            options: clip_expert::SelectOptions::default(),
        },
    )
    .expect("run both clips");
    assert_eq!(summary.run.outputs.len(), 4, "two clips × two aspects");
    assert_eq!(summary.run.outputs[0].label, "clip_01:9x16");
    assert_eq!(summary.run.outputs[2].label, "clip_02:9x16");
    let first = summary.run.outputs[0].sequence.expect("first portrait");
    let second = summary.run.outputs[2].sequence.expect("second portrait");
    assert_ne!(first, second, "each selected clip derives its own sequence");
    let project = context.show().expect("project");
    assert_eq!(project.sequences.len(), 5, "base + two clips × two aspects");
    for id in [first, second] {
        let sequence = project.sequence(id).expect("derived sequence");
        assert_eq!(
            sequence.timeline.end(),
            nle_core::Seconds::from_integer(2),
            "each derived sequence is its own clip duration"
        );
    }
    let run_file = context.workspace().join(&summary.run_path);
    let stored: nle_expert_kit::RunRecord =
        serde_json::from_slice(&std::fs::read(&run_file).expect("read run")).expect("parse run");
    assert_eq!(stored.outputs.len(), 4);
    assert_eq!(stored.status, nle_expert_kit::RunStatus::Applied);
}

#[test]
fn a_failed_run_records_the_failed_status() {
    let show = common::Show::new();
    let mut context = show.open();
    let seeded = show.seed(&mut context);
    let selection = serde_json::json!({
        "schema": "clip.selection/3",
        "prompt": "bad asset",
        "prompt_hash": "0000000000000000",
        "asset": seeded.asset,
        "asset_name": "missing.mp4",
        "transcript_hash": seeded.hash,
        "models": {"miner": "fixture", "reviewer": "off"},
        "constraints": {
            "max_clips": 1,
            "min_dur": "4/1",
            "max_dur": "60/1",
            "pad": "0/1",
            "composite": false
        },
        "chunks": 1,
        "failed_chunks": [],
        "clips": [{
            "id": "clip_01",
            "start": "0/1",
            "end": "2/1",
            "quote": "first take",
            "reason": "first pick",
            "score": 2.0,
            "approved": false
        }]
    });
    let bytes = serde_json::to_vec_pretty(&selection).expect("json");
    context
        .artifacts()
        .put("bad-selection", "selections/bad.json", &bytes)
        .expect("write selection");
    let error = clip_expert::run(
        &mut context,
        &clip_expert::RunOptions {
            prompt: "failed run".into(),
            propose_only: false,
            options: clip_expert::SelectOptions {
                selection_path: Some("selections/bad.json".into()),
                ..Default::default()
            },
        },
    )
    .expect_err("stale selection fails the run");
    assert!(!error.to_string().is_empty());
    let record_path = context.workspace().join("runs/1.json");
    let record: nle_expert_kit::RunRecord =
        serde_json::from_slice(&std::fs::read(&record_path).expect("run record"))
            .expect("parse run");
    assert_eq!(record.status, nle_expert_kit::RunStatus::Failed);
}
