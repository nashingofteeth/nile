//! End-to-end `course verify` with a fake nile frames producer.

use std::os::unix::fs::PermissionsExt;
use std::process::Command;

#[test]
fn verify_extracts_scores_and_applies_visuals() {
    let dir = tempfile::tempdir().expect("temp dir");
    let project = dir.path().join("nile.json");
    std::fs::write(&project, "{}").expect("project");
    let fake = dir.path().join("fake-nile.py");
    std::fs::write(
        &fake,
        r#"#!/usr/bin/env python3
import os, sys
out = None
args = sys.argv[1:]
for i, arg in enumerate(args):
    if arg == '--out':
        out = args[i + 1]
os.makedirs(out, exist_ok=True)
open(os.path.join(out, 'frame_0000.ppm'), 'wb').write(b'P6\n2 1\n255\n' + bytes([100,100,100,101,101,101]))
"#,
    )
    .expect("fake");
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let inventory = dir.path().join("inventory.json");
    std::fs::write(
        &inventory,
        r#"{"shoots":[{"shoot":"s1","cameras":[
            {"number":1,"parts":[{"asset":1,"group_start":"0/1","duration":"1000/1"}]},
            {"number":2,"parts":[{"asset":2,"group_start":"0/1","duration":"1000/1"}]}
        ]}]}"#,
    )
    .expect("inventory");
    let coverage = dir.path().join("coverage.json");
    std::fs::write(
        &coverage,
        r#"{"items":{"skills.template":{
            "id":"skills.template","title":"Cut out a template","section":"Skills","expect":"cut a template",
            "status":"covered","underlying":"covered","spoken":true,"demo":true,"clarity":"clear",
            "flags":[],"reasons":[],
            "hits":[{"shoot":"s1","start":100,"end":110,"kind":"demo","confidence":0.9,"quote":"cut the template"}],
            "flubs":[],"signals":[],"hasClearTeach":true,"hasTeach":true,"demoStyle":"hands",
            "delivery":{"needsRerecord":false,"clearFumbled":false,"unclearTeach":[],"flubs":[]}
        }}}"#,
    )
    .expect("coverage");
    let out = dir.path().join("evidence");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "verify",
            "--nile-project",
            project.to_str().expect("utf-8"),
            "--inventory",
            inventory.to_str().expect("utf-8"),
            "--coverage",
            coverage.to_str().expect("utf-8"),
            "--out",
            out.to_str().expect("utf-8"),
            "--nile",
            fake.to_str().expect("utf-8"),
        ])
        .output()
        .expect("spawn course verify");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(
        report["items"]["skills.template"]["visual"]["verdict"],
        "live"
    );
    assert_eq!(
        report["verify"]["skills.template"]["signature"],
        "s1@90-120"
    );
    assert_eq!(report["verify"]["skills.template"]["frames"], 2);
    assert_eq!(report["counts"]["covered"], 1);
    assert_eq!(report["errors"], serde_json::json!([]));
    assert!(out.join("skills.template/sheet.ppm").exists());
    assert!(out.join("skills.template/cam1_w1_0000.ppm").exists());

    let verify = dir.path().join("verify.json");
    std::fs::write(&verify, serde_json::to_vec(&report).expect("verify json")).expect("verify");
    let cached_out = dir.path().join("cached");
    let cached = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "verify",
            "--nile-project",
            project.to_str().expect("utf-8"),
            "--inventory",
            inventory.to_str().expect("utf-8"),
            "--coverage",
            coverage.to_str().expect("utf-8"),
            "--verify",
            verify.to_str().expect("utf-8"),
            "--out",
            cached_out.to_str().expect("utf-8"),
            "--nile",
            "/bin/false",
        ])
        .output()
        .expect("spawn course verify");
    assert!(
        cached.status.success(),
        "{}",
        String::from_utf8_lossy(&cached.stderr)
    );
    let cached: serde_json::Value = serde_json::from_slice(&cached.stdout).expect("json");
    assert_eq!(cached["cached"], 1);
    assert_eq!(cached["errors"], serde_json::json!([]));
    assert_eq!(
        cached["items"]["skills.template"]["visual"]["verdict"],
        "live"
    );

    let failed_out = dir.path().join("failed");
    let failed = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "verify",
            "--nile-project",
            project.to_str().expect("utf-8"),
            "--inventory",
            inventory.to_str().expect("utf-8"),
            "--coverage",
            coverage.to_str().expect("utf-8"),
            "--out",
            failed_out.to_str().expect("utf-8"),
            "--nile",
            "/bin/false",
        ])
        .output()
        .expect("spawn course verify");
    assert!(failed.status.success());
    let failed: serde_json::Value = serde_json::from_slice(&failed.stdout).expect("json");
    assert_eq!(failed["items"]["skills.template"]["visualStale"], true);
    assert!(!failed["errors"].as_array().expect("errors").is_empty());
}

#[test]
fn fractional_work_cameras_are_refused() {
    let dir = tempfile::tempdir().expect("temp dir");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "verify",
            "--nile-project",
            dir.path().join("nile.json").to_str().expect("utf-8"),
            "--inventory",
            dir.path().join("inventory.json").to_str().expect("utf-8"),
            "--coverage",
            dir.path().join("coverage.json").to_str().expect("utf-8"),
            "--out",
            dir.path().join("out").to_str().expect("utf-8"),
            "--work-cams",
            "2.5,3",
        ])
        .output()
        .expect("spawn course verify");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("whole camera"));
}
