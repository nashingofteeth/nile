//! `clipgen inspect` and `clipgen certify`: the end-to-end fixture loop.

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

fn manifest() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("expert.json")
}

fn clipgen(show: &common::Show, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_clipgen"))
        .args(args)
        .args([
            "--project",
            show.root().to_str().expect("utf-8 path"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
        ])
        .env("NILE_BIN", common::nile_bin())
        .output()
        .expect("spawn clipgen")
}

fn show_json(show: &common::Show) -> Value {
    let out = Command::new(common::nile_bin())
        .current_dir(show.root())
        .args(["--project", "nile.json", "show", "--json"])
        .output()
        .expect("spawn nile show");
    assert!(
        out.status.success(),
        "nile show: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("project json")
}

#[test]
fn inspect_reports_the_read_only_project_surface() {
    let show = common::Show::new();
    let mut context = show.open();
    show.seed(&mut context);
    drop(context);
    let project = show.root().join("nile.json");
    let before = std::fs::read(&project).expect("project bytes");

    let out = clipgen(&show, &["inspect"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).expect("inspect json");
    assert_eq!(report["active_sequence"], 1);
    assert_eq!(report["sequences"], 1);
    assert_eq!(report["video_tracks"], 1);
    assert_eq!(report["media"], 2);
    assert_eq!(report["transcripts"], 1);
    assert_eq!(report["selection"], false);
    assert_eq!(
        std::fs::read(&project).expect("project bytes after inspect"),
        before,
        "inspect never writes the project file"
    );
    let workspace = show.root().join("experts/clip");
    assert!(!workspace.join("runs").exists(), "inspect creates no run");
    assert!(
        !workspace.join("certifications").exists(),
        "inspect creates no certification"
    );
    assert!(
        !workspace.join("selections").exists(),
        "inspect creates no selection"
    );
}

#[test]
fn certify_fixture_runs_the_whole_loop_with_evidence() {
    let show = common::Show::new();
    let mut context = show.open();
    show.seed(&mut context);
    drop(context);

    let out = clipgen(
        &show,
        &[
            "certify",
            "--no-selection",
            "--prompt",
            "fixture certification",
        ],
    );
    assert!(
        out.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).expect("certification json");
    assert_eq!(report["schema"], "nile.expert-certification/1");
    assert_eq!(report["expert"], "clip");
    assert_eq!(report["expert_version"], "0.1.0");
    assert_eq!(report["prompt"], "fixture certification");
    assert_eq!(report["certified"], true);
    assert!(report["failure"].is_null());
    let base = report["base_revision"].as_u64().expect("base revision");
    let final_revision = report["final_revision"].as_u64().expect("final revision");
    assert!(final_revision > base, "{report}");

    let steps = report["steps"].as_array().expect("steps");
    let names: Vec<&str> = steps
        .iter()
        .map(|step| step["name"].as_str().expect("step name"))
        .collect();
    assert_eq!(names, ["inspect", "propose", "review", "apply", "record"]);
    for step in steps {
        assert_eq!(step["ok"], true, "{step}");
        assert!(!step["detail"].as_str().expect("detail").is_empty());
    }

    let evidence = report["evidence"].as_array().expect("evidence");
    assert_eq!(evidence.len(), 1);
    let bundle = &evidence[0];
    assert_eq!(bundle["provenance"]["expert"], "clip");
    assert_eq!(bundle["provenance"]["actor"]["Agent"], "clip/0.1.0");
    let verdicts = bundle["expectations"].as_array().expect("verdicts");
    assert_eq!(verdicts.len(), 2, "{bundle}");
    assert!(
        verdicts
            .iter()
            .all(|verdict| verdict["result"] == "pass" && verdict["check"] == "cam"),
        "{bundle}"
    );
    assert!(
        !bundle["diff"]["sequences"]
            .as_array()
            .expect("diff sequences")
            .is_empty(),
        "{bundle}"
    );
    let refs = &bundle["refs"];
    assert!(
        refs["stills"]
            .as_array()
            .is_some_and(|stills| !stills.is_empty())
            || refs["contact_sheet"].is_object()
            || refs["reports"]
                .as_array()
                .is_some_and(|reports| !reports.is_empty()),
        "review refs must be present: {refs}"
    );

    let run_path = report["run_path"].as_str().expect("run path");
    assert_eq!(run_path, "runs/1.json");
    assert_eq!(report["run"]["status"], "applied");
    assert_eq!(report["run"]["evidence"].as_array().map(Vec::len), Some(1));
    let outputs = report["run"]["outputs"].as_array().expect("outputs");
    assert_eq!(outputs.len(), 2);
    assert!(
        outputs
            .iter()
            .all(|output| output["sequence"].as_u64().is_some())
    );

    let workspace = show.root().join("experts/clip");
    let stored = workspace.join("certifications/1.json");
    let stored_bytes = std::fs::read(&stored).expect("certification artifact");
    let stored_report: Value = serde_json::from_slice(&stored_bytes).expect("stored report");
    assert_eq!(stored_report["certified"], true);
    assert_eq!(stored_report["evidence"].as_array().map(Vec::len), Some(1));
    assert!(workspace.join(run_path).is_file());
    assert!(!workspace.join("deliverables").exists());
    assert!(!workspace.join("reports").exists());
    assert!(
        !show.root().join(".nile/project-nile.json/jobs").exists(),
        "certification never submits a render job"
    );
    let project = show_json(&show);
    assert_eq!(
        project["sequences"].as_array().map(Vec::len),
        Some(3),
        "base + portrait + landscape sequences: {project}"
    );
}

#[test]
fn certify_without_a_transcript_explains_the_propose_failure() {
    let show = common::Show::new();
    let out = clipgen(
        &show,
        &[
            "certify",
            "--no-selection",
            "--prompt",
            "missing transcript",
        ],
    );
    assert!(
        !out.status.success(),
        "a failed certification exits non-zero"
    );
    let report: Value = serde_json::from_slice(&out.stdout).expect("failure report json");
    assert_eq!(report["certified"], false);
    assert_eq!(report["failure"]["step"], "propose");
    assert!(
        report["failure"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("no transcript")),
        "{report}"
    );
    let steps = report["steps"].as_array().expect("steps");
    let last = steps.last().expect("a recorded failed stage");
    assert_eq!(last["name"], "propose");
    assert_eq!(last["ok"], false);
    assert_eq!(report["run"]["status"], "failed");
    assert_eq!(report["run_path"], "runs/1.json");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("certification failed at propose"),
        "the CLI error names the failed stage: {stderr}"
    );
    let stored: Value = serde_json::from_slice(
        &std::fs::read(show.root().join("experts/clip/certifications/1.json"))
            .expect("failed certification artifact"),
    )
    .expect("stored failure report");
    assert_eq!(stored["certified"], false);
    assert_eq!(stored["failure"]["step"], "propose");
    let project = show_json(&show);
    assert_eq!(
        project["sequences"].as_array().map(Vec::len),
        Some(1),
        "a failed certification applies nothing"
    );
}
