//! The project-free visual score document CLI.

use std::process::Command;

fn run(path: &std::path::Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_clipgen"))
        .args(["visual-score", "--per-cam", path.to_str().expect("utf-8")])
        .output()
        .expect("spawn clipgen visual-score")
}

#[test]
fn validates_and_prints_a_per_cam_document() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("scores.json");
    std::fs::write(
        &path,
        r#"{"per_cam":{
          "1":{"score":0.421,"sharp":93.0,"luma":78.3,"frames_with_face":0,"frames":161,"motion":0.521},
          "2":{"score":0.664,"sharp":724.8,"luma":93.9,"frames_with_face":0,"frames":161,"motion":1.658}
        }}"#,
    )
    .expect("scores");
    let output = run(&path);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(value["per_cam"]["1"]["score"], 0.421);
    assert_eq!(value["per_cam"]["2"]["frames"], 161);
}

#[test]
fn faces_rows_are_refused() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("rows.json");
    std::fs::write(
        &path,
        r#"{"frames":[{"cam":1,"sharp":1.0,"luma":110.0,"faces":[]}]}"#,
    )
    .expect("rows");
    let output = run(&path);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("per_cam"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn a_bare_map_is_accepted_and_an_empty_object_is_refused() {
    let dir = tempfile::tempdir().expect("temp dir");
    let bare = dir.path().join("bare.json");
    std::fs::write(
        &bare,
        r#"{"1":{"score":0.4,"sharp":1.0,"luma":110.0,
             "frames_with_face":0,"frames":1,"motion":0.5}}"#,
    )
    .expect("bare");
    let output = run(&bare);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(value["per_cam"]["1"]["score"], 0.4);
    let empty = dir.path().join("empty.json");
    std::fs::write(&empty, "{}").expect("empty");
    assert!(!run(&empty).status.success());
}
