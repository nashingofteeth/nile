//! `clipgen feedback`: annotations become expert cases, and stay one case.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn manifest() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("expert.json")
}

fn nile(root: &Path, args: &[&str]) -> String {
    let out = Command::new(common::nile_bin())
        .current_dir(root)
        .args(["--project", "nile.json"])
        .args(args)
        .output()
        .expect("spawn nile");
    assert!(
        out.status.success(),
        "nile {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn add_note(root: &Path, text: &str, at: &str) -> u32 {
    let out = nile(root, &["annotation", "add", text, "--timeline", "--at", at]);
    out.split_whitespace()
        .find_map(|word| word.trim_start_matches('#').parse::<u32>().ok())
        .unwrap_or_else(|| panic!("no annotation id in {out:?}"))
}

#[test]
fn annotations_become_one_reopened_case() {
    let show = common::Show::new();
    let root = show.root();
    let first = add_note(root, "crop is too tight", "1");
    let feedback = Command::new(env!("CARGO_BIN_EXE_clipgen"))
        .current_dir(root)
        .args([
            "feedback",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
        ])
        .env("NILE_BIN", common::nile_bin())
        .output()
        .expect("spawn clipgen feedback");
    assert!(
        feedback.status.success(),
        "feedback: {}",
        String::from_utf8_lossy(&feedback.stderr)
    );
    let summary: Value = serde_json::from_slice(&feedback.stdout).expect("feedback json");
    assert_eq!(summary["created"], 1);

    let case_path = root.join(format!("experts/clip/cases/feedback_a{first}_crop.json"));
    let case: Value =
        serde_json::from_slice(&std::fs::read(&case_path).expect("the case file")).expect("json");
    assert_eq!(case["state"], "open");
    assert_eq!(case["data"]["category"], "crop");

    // A second note at the same moment is the same case, not a twin.
    let second = add_note(root, "crop still too tight", "1.1");
    let feedback = Command::new(env!("CARGO_BIN_EXE_clipgen"))
        .current_dir(root)
        .args([
            "feedback",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
        ])
        .env("NILE_BIN", common::nile_bin())
        .output()
        .expect("spawn clipgen feedback");
    assert!(feedback.status.success());
    let summary: Value = serde_json::from_slice(&feedback.stdout).expect("feedback json");
    assert_eq!(summary["created"], 0);
    assert!(
        summary["updated"].as_u64().expect("updated") >= 1,
        "the note updated the existing case"
    );
    let cases = std::fs::read_dir(root.join("experts/clip/cases"))
        .expect("cases dir")
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
        .count();
    assert_eq!(cases, 1, "one case for one moment");
    assert_ne!(second, first);

    // Resolving the latest note alone keeps the case open; both resolve it.
    nile(root, &["annotation", "resolve", &second.to_string()]);
    let feedback = Command::new(env!("CARGO_BIN_EXE_clipgen"))
        .current_dir(root)
        .args([
            "feedback",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
        ])
        .env("NILE_BIN", common::nile_bin())
        .output()
        .expect("spawn clipgen feedback");
    assert!(feedback.status.success());
    let case: Value =
        serde_json::from_slice(&std::fs::read(&case_path).expect("the case file")).expect("json");
    assert_eq!(case["state"], "open", "the first note is still open");
    nile(root, &["annotation", "resolve", &first.to_string()]);
    let feedback = Command::new(env!("CARGO_BIN_EXE_clipgen"))
        .current_dir(root)
        .args([
            "feedback",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
        ])
        .env("NILE_BIN", common::nile_bin())
        .output()
        .expect("spawn clipgen feedback");
    assert!(feedback.status.success());
    let case: Value =
        serde_json::from_slice(&std::fs::read(&case_path).expect("the case file")).expect("json");
    assert_eq!(case["state"], "addressed");

    // Removing the notes retires the case instead of leaving stale feedback.
    nile(root, &["annotation", "rm", &first.to_string()]);
    nile(root, &["annotation", "rm", &second.to_string()]);
    let feedback = Command::new(env!("CARGO_BIN_EXE_clipgen"))
        .current_dir(root)
        .args([
            "feedback",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
        ])
        .env("NILE_BIN", common::nile_bin())
        .output()
        .expect("spawn clipgen feedback");
    assert!(feedback.status.success());
    let summary: Value = serde_json::from_slice(&feedback.stdout).expect("feedback json");
    assert_eq!(summary["retired"], 1);
    let case: Value =
        serde_json::from_slice(&std::fs::read(&case_path).expect("the case file")).expect("json");
    assert_eq!(case["state"], "dismissed");
    assert_eq!(case["data"]["retired"], Value::Bool(true));

    let unknown = Command::new(env!("CARGO_BIN_EXE_clipgen"))
        .current_dir(root)
        .args([
            "feedback",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
            "--sequence",
            "99",
        ])
        .env("NILE_BIN", common::nile_bin())
        .output()
        .expect("spawn clipgen feedback");
    assert!(!unknown.status.success());
    assert!(
        String::from_utf8_lossy(&unknown.stderr).contains("sequence #99 not found"),
        "{}",
        String::from_utf8_lossy(&unknown.stderr)
    );
}
