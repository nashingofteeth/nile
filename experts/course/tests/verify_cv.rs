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
fn ppm_extra_whitespace_or_comment_before_pixels_is_tolerated() {
    let dir = tempfile::tempdir().expect("temp dir");
    let frames = dir.path().join("frames");
    std::fs::create_dir(&frames).expect("frames");
    std::fs::write(
        frames.join("frame_0000.ppm"),
        [b"P6\n2 1\n255 # hi\n".as_slice(), &[10, 20, 30, 40, 50, 60]].concat(),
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
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["frames"].as_array().expect("frames").len(), 1);
    assert!(report["frames"][0]["luma"].as_f64().expect("luma") > 0.0);
}

#[test]
fn ppm_trailing_bytes_do_not_eat_the_first_pixel() {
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
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    let luma = report["frames"][0]["luma"].as_f64().expect("luma");
    assert!((luma - 21.416).abs() < 0.01, "{luma}");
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
