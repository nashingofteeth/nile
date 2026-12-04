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
