//! The project-free visual score CLI.

use std::process::Command;

#[test]
fn moving_work_cams_score_live() {
    let dir = tempfile::tempdir().expect("temp dir");
    let frames = dir.path().join("frames.json");
    std::fs::write(
        &frames,
        r#"{"frames":[
          {"cam":2,"luma":70,"activity":{"mag":1200000}},
          {"cam":3,"luma":70,"activity":{"mag":1200000}},
          {"cam":1,"luma":70,"faces":[{"x":0.5}],"activity":{"mag":1000000}}
        ]}"#,
    )
    .expect("frames");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args(["verify-score", "--frames", frames.to_str().expect("utf-8")])
        .output()
        .expect("spawn course verify-score");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let score: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(score["verdict"], "live");
    assert_eq!(score["motionShare"], 1.0);
    assert_eq!(score["faceShare"], 1.0);
    assert_eq!(score["cams"]["2"]["frames"], 1);
}

#[test]
fn black_frames_are_unusable_and_bad_input_is_typed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let frames = dir.path().join("frames.json");
    std::fs::write(
        &frames,
        r#"[{"cam":2,"luma":0,"activity":{"mag":0}},{"cam":3,"luma":0,"activity":{"mag":0}}]"#,
    )
    .expect("frames");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args(["verify-score", "--frames", frames.to_str().expect("utf-8")])
        .output()
        .expect("spawn course verify-score");
    assert!(output.status.success());
    let score: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(score["verdict"], "unusable");

    std::fs::write(&frames, r#"{"frames":5}"#).expect("frames");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args(["verify-score", "--frames", frames.to_str().expect("utf-8")])
        .output()
        .expect("spawn course verify-score");
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("frames"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
