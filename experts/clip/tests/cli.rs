//! `clipgen` prints the human-facing error, not the `Debug` enum.

mod common;

use std::path::Path;
use std::process::Command;

#[test]
fn a_rate_less_project_prints_display_not_debug() {
    let dir = tempfile::tempdir().expect("a temp project");
    let init = Command::new(common::nile_bin())
        .current_dir(dir.path())
        .args(["--project", "nile.json", "init"])
        .output()
        .expect("spawn nile init");
    assert!(
        init.status.success(),
        "nile init: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("expert.json");
    let out = Command::new(env!("CARGO_BIN_EXE_clipgen"))
        .args([
            "plan",
            "--project",
            dir.path().to_str().expect("a utf-8 temp path"),
            "--manifest",
            manifest.to_str().expect("a utf-8 manifest path"),
        ])
        .env("NILE_BIN", common::nile_bin())
        .output()
        .expect("spawn clipgen plan");

    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        out.status.code(),
        Some(1),
        "a refusal exits non-zero: {stderr}"
    );
    assert!(
        stderr.contains("Error: the sequence has no frame rate"),
        "the human-facing Display message is printed: {stderr}"
    );
    assert!(
        stderr.contains("set its fps explicitly"),
        "the message names the fix: {stderr}"
    );
    assert!(
        !stderr.contains("NoBaseRate"),
        "the Debug enum must not leak to stderr: {stderr}"
    );
}

#[test]
fn zero_or_duplicate_work_cams_are_refused() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("expert.json");
    for value in ["0,0", "2,2", "0,2"] {
        let out = Command::new(env!("CARGO_BIN_EXE_clipgen"))
            .args([
                "plan",
                "--project",
                dir.path().to_str().expect("a utf-8 temp path"),
                "--manifest",
                manifest.to_str().expect("a utf-8 manifest path"),
                "--angles",
                "--angle-fixture",
                "/x",
                "--per-cam",
                "/x",
                "--work-cams",
                value,
            ])
            .output()
            .expect("spawn clipgen plan");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{value}: {stderr}");
        assert!(
            stderr.contains("--work-cams"),
            "{value}: the message names the flag: {stderr}"
        );
    }
}

#[test]
fn per_cam_needs_a_judge_source() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("expert.json");
    let out = Command::new(env!("CARGO_BIN_EXE_clipgen"))
        .args([
            "plan",
            "--project",
            dir.path().to_str().expect("a utf-8 temp path"),
            "--manifest",
            manifest.to_str().expect("a utf-8 manifest path"),
            "--angles",
            "--per-cam",
            "/x",
        ])
        .output()
        .expect("spawn clipgen plan");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{stderr}");
    assert!(
        stderr.contains("--angle-fixture or --judge-sheet"),
        "the message names both judge sources: {stderr}"
    );
}

#[test]
fn work_cams_are_accepted_without_per_cam() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("expert.json");
    let out = Command::new(env!("CARGO_BIN_EXE_clipgen"))
        .args([
            "plan",
            "--project",
            dir.path().to_str().expect("a utf-8 temp path"),
            "--manifest",
            manifest.to_str().expect("a utf-8 manifest path"),
            "--angles",
            "--angle-fixture",
            "/x",
            "--work-cams",
            "1,2",
        ])
        .output()
        .expect("spawn clipgen plan");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{stderr}");
    assert!(
        !stderr.contains("--per-cam"),
        "role selection must not require per-cam scores: {stderr}"
    );
}

#[test]
fn corrections_help_names_windows_and_merged_entries() {
    let out = Command::new(env!("CARGO_BIN_EXE_clipgen"))
        .args(["corrections", "--help"])
        .output()
        .expect("spawn help");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("window"), "{text}");
    assert!(text.contains("merging its entries"), "{text}");
    assert!(text.contains("speaker-hold"), "{text}");
}

#[test]
fn status_help_is_the_read_only_summary() {
    let out = Command::new(env!("CARGO_BIN_EXE_clipgen"))
        .args(["status", "--help"])
        .output()
        .expect("spawn help");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("read-only"), "{text}");
    assert!(!text.contains("Deliver every"), "{text}");
}

#[test]
fn turns_need_frames_and_pins_need_turns() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("expert.json");
    let base = |extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_clipgen"))
            .args([
                "plan",
                "--project",
                dir.path().to_str().expect("a utf-8 temp path"),
                "--manifest",
                manifest.to_str().expect("a utf-8 manifest path"),
            ])
            .args(extra)
            .output()
            .expect("spawn clipgen plan")
    };

    let out = base(&["--turns", "/turns.jsonl"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{stderr}");
    assert!(stderr.contains("--turns needs --frames"), "{stderr}");

    let out = base(&["--speaker-pin", "speaker_0=left"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{stderr}");
    assert!(
        stderr.contains("--speaker-pin/--speakers/--subjects need --turns"),
        "{stderr}"
    );

    let out = base(&["--subjects", "/subjects.json"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{stderr}");
    assert!(
        stderr.contains("--speaker-pin/--speakers/--subjects need --turns"),
        "{stderr}"
    );

    let out = base(&["--frames", "/frames.json", "--turns", "/turns.jsonl"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr.contains("--angle-fixture or --judge-sheet"),
        "--frames with --turns is the speaker path: {stderr}"
    );
}

#[test]
fn feedback_help_lists_dismissal_and_case_selection() {
    for (command, needles) in [
        ("feedback", &["--dismiss", "--reopen"]),
        ("directives", &["--case", "--drop-case"]),
        ("corrections", &["--case", "--drop-case"]),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_clipgen"))
            .args([command, "--help"])
            .output()
            .expect("spawn help");
        assert!(out.status.success(), "{command} help");
        let text = String::from_utf8_lossy(&out.stdout);
        for needle in needles {
            assert!(
                text.contains(needle),
                "{command} help lacks {needle}: {text}"
            );
        }
    }
}

#[test]
fn plan_help_names_judge_columns() {
    let out = Command::new(env!("CARGO_BIN_EXE_clipgen"))
        .args(["plan", "--help"])
        .output()
        .expect("spawn help");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("--judge-columns"), "{text}");
}
