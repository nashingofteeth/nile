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

fn clipgen(root: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_clipgen"))
        .current_dir(root)
        .args(args)
        .args([
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
        ])
        .env("NILE_BIN", common::nile_bin())
        .output()
        .expect("spawn clipgen")
}

#[test]
fn selecting_a_case_keeps_the_other_cases_correction() {
    let show = common::Show::new();
    let root = show.root();
    add_note(root, "use cam 2 for this moment", "1");
    add_note(root, "avoid cam 2", "2");
    let feedback = clipgen(root, &["feedback"]);
    assert!(
        feedback.status.success(),
        "feedback: {}",
        String::from_utf8_lossy(&feedback.stderr)
    );

    let all = clipgen(root, &["corrections", "--write"]);
    assert!(
        all.status.success(),
        "corrections: {}",
        String::from_utf8_lossy(&all.stderr)
    );
    let path = root.join("experts/clip/corrections.json");
    let before: Value =
        serde_json::from_slice(&std::fs::read(&path).expect("corrections file")).expect("json");
    let pin_case = before["pins"][0]["sources"][0]
        .as_str()
        .expect("the pin's case")
        .to_string();
    let avoid_case = before["avoid"][0]["sources"][0]
        .as_str()
        .expect("the avoid's case")
        .to_string();
    assert_ne!(pin_case, avoid_case);

    // Re-distilling one case must not retract the other's avoid entry.
    let one = clipgen(root, &["corrections", "--case", &pin_case, "--write"]);
    assert!(
        one.status.success(),
        "corrections --case: {}",
        String::from_utf8_lossy(&one.stderr)
    );
    let after: Value =
        serde_json::from_slice(&std::fs::read(&path).expect("corrections file")).expect("json");
    assert!(
        after["pins"]
            .as_array()
            .expect("pins")
            .iter()
            .any(|pin| pin["sources"][0] == pin_case),
        "{after}"
    );
    assert!(
        after["avoid"]
            .as_array()
            .expect("avoid")
            .iter()
            .any(|avoid| avoid["sources"][0] == avoid_case),
        "the unselected avoid entry survived: {after}"
    );
}

#[test]
fn crop_notes_keep_each_shots_source_window() {
    let show = common::Show::new();
    let root = show.root();
    add_note(root, "move crop left", "1");
    add_note(root, "move crop right", "3");
    let feedback = clipgen(root, &["feedback"]);
    assert!(
        feedback.status.success(),
        "feedback: {}",
        String::from_utf8_lossy(&feedback.stderr)
    );
    let corrections = clipgen(root, &["corrections", "--write"]);
    assert!(
        corrections.status.success(),
        "corrections: {}",
        String::from_utf8_lossy(&corrections.stderr)
    );
    let document: Value = serde_json::from_slice(
        &std::fs::read(root.join("experts/clip/corrections.json")).expect("corrections file"),
    )
    .expect("json");
    let crops = document["crops"].as_array().expect("crops");
    assert_eq!(crops.len(), 2, "{document}");
    assert_eq!(crops[0]["asset"], 1);
    assert_eq!(crops[0]["start"], 0.0);
    assert_eq!(crops[0]["end"], 2.0);
    assert!(crops[0]["shift_x"].as_f64().expect("shift") < 0.0);
    assert_eq!(crops[1]["asset"], 2);
    assert_eq!(crops[1]["start"], 0.0);
    assert_eq!(crops[1]["end"], 2.0);
    assert!(crops[1]["shift_x"].as_f64().expect("shift") > 0.0);
}
