//! The project-free visual CV sidecar CLI.

use std::path::Path;
use std::process::Command;

fn ppm(path: &Path, value: u8) {
    std::fs::write(
        path,
        [
            b"P6\n2 1\n255\n".as_slice(),
            &[value, value, value, value, value, value],
        ]
        .concat(),
    )
    .expect("ppm");
}

#[test]
fn the_sidecar_scores_a_live_window_and_writes_a_sheet() {
    let dir = tempfile::tempdir().expect("temp dir");
    let frames = dir.path().join("frames");
    std::fs::create_dir(&frames).expect("frames");
    ppm(&frames.join("cam2_s1_w0_001.ppm"), 0);
    ppm(&frames.join("cam2_s1_w0_002.ppm"), 255);
    let sheet = dir.path().join("sheet.ppm");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "verify-cv",
            "--frames-dir",
            frames.to_str().expect("utf-8"),
            "--sheet",
            sheet.to_str().expect("utf-8"),
        ])
        .output()
        .expect("spawn course verify-cv");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["frames"].as_array().expect("frames").len(), 2);
    assert!(
        report["frames"][1]["activity"]["mag"]
            .as_f64()
            .expect("mag")
            > 0.0
    );
    assert_eq!(report["score"]["verdict"], "live");
    assert_eq!(report["score"]["motionShare"], 1.0);
    assert!(sheet.exists());
    assert!(std::fs::read(&sheet).expect("sheet").starts_with(b"P6"));
}

#[test]
fn nile_frames_output_is_scored_with_a_camera_fallback() {
    let dir = tempfile::tempdir().expect("temp dir");
    let frames = dir.path().join("frames");
    std::fs::create_dir(&frames).expect("frames");
    ppm(&frames.join("frame_0000.ppm"), 0);
    ppm(&frames.join("frame_0001.ppm"), 255);
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "verify-cv",
            "--frames-dir",
            frames.to_str().expect("utf-8"),
            "--cam",
            "2",
        ])
        .output()
        .expect("spawn course verify-cv");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    let rows = report["frames"].as_array().expect("frames");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["cam"], 2.0);
    assert_eq!(report["score"]["verdict"], "live");
}

#[test]
fn ppm_extra_header_bytes_are_rejected() {
    for data in [
        [b"P6\n2 1\n255\n\n".as_slice(), &[1, 2, 3, 4, 5, 6]].concat(),
        [b"P6\n2 1\n255 # hi\n".as_slice(), &[1, 2, 3, 4, 5, 6]].concat(),
    ] {
        let dir = tempfile::tempdir().expect("temp dir");
        let frames = dir.path().join("frames");
        std::fs::create_dir(&frames).expect("frames");
        std::fs::write(frames.join("frame_0000.ppm"), data).expect("ppm");
        let output = Command::new(env!("CARGO_BIN_EXE_course"))
            .args([
                "verify-cv",
                "--frames-dir",
                frames.to_str().expect("utf-8"),
                "--cam",
                "2",
            ])
            .output()
            .expect("spawn course verify-cv");
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("oversized"));
    }
}

#[test]
fn ppm_trailing_bytes_are_rejected_not_eaten() {
    let dir = tempfile::tempdir().expect("temp dir");
    let frames = dir.path().join("frames");
    std::fs::create_dir(&frames).expect("frames");
    std::fs::write(
        frames.join("frame_0000.ppm"),
        [b"P6\n1 1\n255\n".as_slice(), &[32u8, 17, 34], b"\n"].concat(),
    )
    .expect("ppm");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "verify-cv",
            "--frames-dir",
            frames.to_str().expect("utf-8"),
            "--cam",
            "2",
        ])
        .output()
        .expect("spawn course verify-cv");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("oversized"));
}

#[test]
fn an_empty_frames_dir_is_unknown_without_a_sheet() {
    let dir = tempfile::tempdir().expect("temp dir");
    let frames = dir.path().join("frames");
    std::fs::create_dir(&frames).expect("frames");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args(["verify-cv", "--frames-dir", frames.to_str().expect("utf-8")])
        .output()
        .expect("spawn course verify-cv");
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["score"]["verdict"], "unknown");
}

#[test]
fn work_cam_options_change_the_score() {
    let dir = tempfile::tempdir().expect("temp dir");
    let frames = dir.path().join("frames");
    std::fs::create_dir(&frames).expect("frames");
    for index in 0..4 {
        ppm(
            &frames.join(format!("cam4_s1_w0_{:03}.ppm", index + 1)),
            100,
        );
    }
    let run = |extra: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_course"))
            .args(["verify-cv", "--frames-dir", frames.to_str().expect("utf-8")])
            .args(extra)
            .output()
            .expect("spawn course verify-cv");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&output.stdout).expect("json")
    };
    assert_eq!(run(&[])["score"]["verdict"], "live");
    assert_eq!(run(&["--work-cams", "4,5"])["score"]["verdict"], "static");
}

#[test]
fn an_empty_frames_dir_with_a_sheet_fails() {
    let dir = tempfile::tempdir().expect("temp dir");
    let frames = dir.path().join("frames");
    std::fs::create_dir(&frames).expect("frames");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "verify-cv",
            "--frames-dir",
            frames.to_str().expect("utf-8"),
            "--sheet",
            dir.path().join("sheet.ppm").to_str().expect("utf-8"),
        ])
        .output()
        .expect("spawn course verify-cv");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("contact sheet"));
}

#[test]
fn black_frames_are_unusable() {
    let dir = tempfile::tempdir().expect("temp dir");
    let frames = dir.path().join("frames");
    std::fs::create_dir(&frames).expect("frames");
    ppm(&frames.join("cam2_s1_w0_001.ppm"), 0);
    ppm(&frames.join("cam2_s1_w0_002.ppm"), 0);
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args(["verify-cv", "--frames-dir", frames.to_str().expect("utf-8")])
        .output()
        .expect("spawn course verify-cv");
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["score"]["verdict"], "unusable");
}

#[test]
fn a_hung_sidecar_times_out() {
    let dir = tempfile::tempdir().expect("temp dir");
    let frames = dir.path().join("frames");
    std::fs::create_dir(&frames).expect("frames");
    ppm(&frames.join("cam2_s1_w0_001.ppm"), 70);
    let script = dir.path().join("hang.py");
    std::fs::write(&script, "import time\ntime.sleep(5)\n").expect("script");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "verify-cv",
            "--frames-dir",
            frames.to_str().expect("utf-8"),
            "--script",
            script.to_str().expect("utf-8"),
            "--timeout",
            "0",
        ])
        .output()
        .expect("spawn course verify-cv");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("did not finish"));
}

#[test]
fn a_bad_script_is_a_typed_error() {
    let dir = tempfile::tempdir().expect("temp dir");
    let frames = dir.path().join("frames");
    std::fs::create_dir(&frames).expect("frames");
    ppm(&frames.join("cam2_s1_w0_001.ppm"), 70);
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "verify-cv",
            "--frames-dir",
            frames.to_str().expect("utf-8"),
            "--script",
            "/definitely/missing.py",
        ])
        .output()
        .expect("spawn course verify-cv");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("visual_cv"));
}

#[test]
fn a_fake_sidecar_reports_unavailable_faces_and_receives_the_model() {
    let dir = tempfile::tempdir().expect("temp dir");
    let script = dir.path().join("fake_cv.py");
    std::fs::write(
        &script,
        r#"
import json
import sys
has_model = "--face-model" in sys.argv
frame = lambda cam, faces: {
    "file": f"cam{cam}_0.ppm",
    "cam": cam,
    "luma": 70.0,
    "activity": None if cam == 1 else {"mag": 1_000_000.0},
    "faces": faces,
}
print(json.dumps({
    "frames": [
        frame(1, [{"x": 0.5, "yaw": 0.05, "mar": 0.12}] if has_model else []),
        frame(2, []),
    ],
    "facesAvailable": has_model,
    "faceBackend": "fake" if has_model else None,
    "mouthAvailable": has_model,
}))
"#,
    )
    .expect("fake sidecar");
    let frames = dir.path().join("frames");
    std::fs::create_dir(&frames).expect("frames");
    ppm(&frames.join("cam1_0.ppm"), 128);
    let run = |extra: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_course"));
        command.args([
            "verify-cv",
            "--frames-dir",
            frames.to_str().expect("utf-8"),
            "--python",
            "python3",
            "--script",
            script.to_str().expect("utf-8"),
        ]);
        command
            .args(extra)
            .output()
            .expect("spawn course verify-cv")
    };
    let without = run(&[]);
    assert!(
        without.status.success(),
        "{}",
        String::from_utf8_lossy(&without.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&without.stdout).expect("json");
    assert_eq!(report["score"]["facesAvailable"], false);
    assert!(
        report["score"].get("faceShare").is_none() || report["score"]["faceShare"].is_null(),
        "{report}"
    );
    assert!(
        report["score"]["notes"]
            .as_array()
            .expect("notes")
            .iter()
            .any(|note| note
                .as_str()
                .is_some_and(|n| n.contains("face detection unavailable"))),
        "{report}"
    );
    assert!(report["frames"][0]["faces"].is_array(), "{report}");
    let with = run(&["--face-model", "/tmp/fake-model.onnx"]);
    assert!(
        with.status.success(),
        "{}",
        String::from_utf8_lossy(&with.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&with.stdout).expect("json");
    assert_eq!(report["score"]["facesAvailable"], true);
    assert_eq!(report["score"]["faceShare"], 1.0);
    assert_eq!(report["frames"][0]["faces"][0]["yaw"], 0.05);
    assert_eq!(report["frames"][0]["faces"][0]["mar"], 0.12);
    assert_eq!(report["frames"][0]["mouthAvailable"], true);
}
