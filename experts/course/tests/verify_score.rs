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
fn lenient_rows_score_like_clipgen_and_options_are_forwarded() {
    let dir = tempfile::tempdir().expect("temp dir");
    let frames = dir.path().join("frames.json");
    std::fs::write(
        &frames,
        r#"[
          {"cam":1,"luma":70,"faces":[{"x":0.5}],"activity":{"mag":"1000000"}},
          {"cam":2,"luma":70,"activity":{"mag":10}},
          {"cam":"3","luma":70,"activity":{"mag":1000000}},
          null
        ]"#,
    )
    .expect("frames");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "verify-score",
            "--frames",
            frames.to_str().expect("utf-8"),
            "--work-cams",
            "1,2",
            "--face-cam",
            "1",
        ])
        .output()
        .expect("spawn course verify-score");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let score: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(score["motionShare"], 0.5);
    assert_eq!(score["faceShare"], 1.0);
    assert_eq!(score["cams"]["2"]["frames"], 1);
    assert!(score["cams"].get("3").is_none());
}

#[test]
fn non_finite_options_are_rejected() {
    let dir = tempfile::tempdir().expect("temp dir");
    let frames = dir.path().join("frames.json");
    std::fs::write(&frames, r#"[{"cam":2,"luma":70}]"#).expect("frames");
    for args in [
        vec!["--min-luma", "NaN"],
        vec!["--motion-min", "inf"],
        vec!["--face-cam", "NaN"],
        vec!["--work-cams", "NaN,3"],
        vec!["--work-cams", "2,3,4"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_course"))
            .args(["verify-score", "--frames", frames.to_str().expect("utf-8")])
            .args(&args)
            .output()
            .expect("spawn course verify-score");
        assert!(!output.status.success(), "{args:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("number"),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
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

#[test]
fn face_luma_and_motion_flags_change_the_score() {
    let dir = tempfile::tempdir().expect("temp dir");
    let frames = dir.path().join("frames.json");
    std::fs::write(
        &frames,
        r#"[
          {"cam":1,"luma":70,"faces":[{"x":0.5}],"activity":{"mag":1000000}},
          {"cam":2,"luma":70,"activity":{"mag":1000000}},
          {"cam":3,"luma":70,"activity":{"mag":1000000}}
        ]"#,
    )
    .expect("frames");
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_course"))
            .args(["verify-score", "--frames", frames.to_str().expect("utf-8")])
            .args(args)
            .output()
            .expect("spawn course verify-score");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&output.stdout).expect("json")
    };
    assert_eq!(run(&["--face-cam", "2"])["faceShare"], 0.0);
    assert_eq!(run(&["--min-luma", "80"])["blackShare"], 1.0);
    assert_eq!(run(&["--motion-min", "2000000"])["motionShare"], 0.0);
}

#[test]
fn unavailable_faces_survive_the_score_round_trip() {
    let dir = tempfile::tempdir().expect("temp dir");
    let frames = dir.path().join("frames.json");
    std::fs::write(
        &frames,
        r#"{"frames":[
          {"cam":1,"luma":70,"faces":[],"activity":{"mag":1000000}},
          {"cam":2,"luma":70,"faces":[],"activity":{"mag":1200000}}
        ],"facesAvailable":false}"#,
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
    assert_eq!(score["facesAvailable"], false);
    assert!(
        score.get("faceShare").is_none() || score["faceShare"].is_null(),
        "{score}"
    );
    assert!(
        score["notes"]
            .as_array()
            .expect("notes")
            .iter()
            .any(|note| note
                .as_str()
                .is_some_and(|n| n.contains("face detection unavailable"))),
        "{score}"
    );
}

#[test]
fn a_per_row_unavailable_flag_is_honoured() {
    let dir = tempfile::tempdir().expect("temp dir");
    let frames = dir.path().join("frames.json");
    std::fs::write(
        &frames,
        r#"[
          {"cam":1,"luma":70,"faces":[],"activity":{"mag":1000000},"facesAvailable":false},
          {"cam":2,"luma":70,"faces":[],"activity":{"mag":1200000},"facesAvailable":false}
        ]"#,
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
    assert_eq!(score["facesAvailable"], false);
}
