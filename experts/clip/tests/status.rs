//! `clipgen status` on an empty project.

mod common;

use std::path::Path;
use std::process::Command;

fn run(show: &common::Show, args: &[&str]) -> serde_json::Value {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("expert.json");
    let out = Command::new(env!("CARGO_BIN_EXE_clipgen"))
        .args(args)
        .args([
            "--project",
            show.root().to_str().expect("utf-8"),
            "--manifest",
            manifest.to_str().expect("utf-8"),
        ])
        .env("NILE_BIN", common::nile_bin())
        .output()
        .expect("spawn clipgen");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("json")
}

#[test]
fn status_reports_an_empty_workspace() {
    let show = common::Show::new();
    let status = run(&show, &["status"]);
    assert!(
        status["workspace"]
            .as_str()
            .is_some_and(|path| path.ends_with("experts/clip")),
        "{status}"
    );
    assert_eq!(status["intents"], serde_json::json!([]));
    assert_eq!(status["intent_states"], serde_json::json!({}));
    assert_eq!(status["deliverables"], serde_json::json!([]));
    assert_eq!(status["directives"], false);
}

#[cfg(unix)]
#[test]
fn status_ignores_a_symlinked_deliverables_dir() {
    let show = common::Show::new();
    let workspace = show.root().join("experts/clip");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let outside = tempfile::tempdir().expect("outside");
    std::fs::write(outside.path().join("secret.txt"), b"x").expect("outside file");
    std::os::unix::fs::symlink(outside.path(), workspace.join("deliverables")).expect("symlink");

    let status = run(&show, &["status"]);
    assert_eq!(status["deliverables"], serde_json::json!([]));
}
