//! `scripts/refuse-live-session` must see a standalone TUI's lock, not only a
//! server's socket.

use std::path::PathBuf;
use std::process::Command;

fn script() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/refuse-live-session")
}

fn project_with_lock(name: &str, owner: &str, pid: u32) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let project = dir.path().join(name);
    std::fs::write(&project, "{}").expect("project");
    let lock = nle_store::state::session_lock_path(&project);
    std::fs::create_dir_all(lock.parent().unwrap()).expect("state dir");
    std::fs::write(&lock, format!("{pid}\n{owner}\n")).expect("lock");
    (dir, project)
}

#[test]
fn a_live_tui_lock_is_refused() {
    let (_dir, project) = project_with_lock("nile.json", "tui", std::process::id());
    let output = Command::new("bash")
        .arg(script())
        .arg(&project)
        .output()
        .expect("run refuse-live-session");
    assert!(!output.status.success(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("live nile TUI"), "{stderr}");
    assert!(stderr.contains(&std::process::id().to_string()), "{stderr}");
}

// A 245-byte name is truncated in the state key; the script must ask nile
// for that key rather than re-deriving `project-<file name>`.
#[test]
fn a_long_project_name_lock_is_refused() {
    let name = format!("{}.json", "x".repeat(240));
    let (_dir, project) = project_with_lock(&name, "tui", std::process::id());
    let output = Command::new("bash")
        .arg(script())
        .arg(&project)
        .output()
        .expect("run refuse-live-session");
    assert!(!output.status.success(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("live nile TUI"), "{stderr}");
    assert!(stderr.contains(&std::process::id().to_string()), "{stderr}");
}

#[test]
fn a_live_serve_lock_is_refused_as_serve() {
    let (_dir, project) = project_with_lock("nile.json", "serve", std::process::id());
    let output = Command::new("bash")
        .arg(script())
        .arg(&project)
        .output()
        .expect("run refuse-live-session");
    assert!(!output.status.success(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("live nile serve"), "{stderr}");
    assert!(stderr.contains(&std::process::id().to_string()), "{stderr}");
}

#[test]
fn a_dead_tui_pid_does_not_block() {
    let (_dir, project) = project_with_lock("nile.json", "tui", u32::MAX);
    let output = Command::new("bash")
        .arg(script())
        .arg(&project)
        .output()
        .expect("run refuse-live-session");
    assert!(output.status.success(), "{output:?}");
}
