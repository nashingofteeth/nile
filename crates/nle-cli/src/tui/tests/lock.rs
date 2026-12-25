//! The TUI's session-lock decision: local owns the project, remote does not.

use super::super::run::lock_for_tui;
use super::*;

#[test]
fn a_local_tui_takes_the_lock_and_a_remote_one_does_not() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("p.json");
    Project::new().save(&path).expect("save");
    let lock = nle_store::state::session_lock_path(&path);
    let socket = nle_store::state::session_socket_path(&path);

    assert!(
        lock_for_tui(&path, true).expect("remote").is_none(),
        "a remote TUI uses its server's lock"
    );
    assert!(!lock.exists(), "remote does not create a second lock");

    let guard = lock_for_tui(&path, false)
        .expect("local")
        .expect("a local TUI owns the lock");
    assert!(lock.exists());
    assert!(!socket.exists(), "a standalone TUI binds no socket");
    let error = lock_for_tui(&path, false).expect_err("a second local TUI must refuse");
    assert!(
        error.to_string().contains("a TUI is already editing"),
        "{error}"
    );
    drop(guard);
    assert!(!lock.exists(), "drop releases the lock");
}

#[test]
fn an_unsaved_fresh_session_writes_no_view_state() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("nile.json");
    let app = App::new(Project::new(), path.clone());
    app.save_session_state();
    assert!(
        !view_state::path(&path).exists(),
        "an untouched fresh session leaves no view sidecar"
    );
}

#[test]
fn a_saved_session_writes_view_state() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("nile.json");
    Project::new().save(&path).expect("save");
    let app = App::new(Project::new(), path.clone());
    app.save_session_state();
    assert!(
        view_state::path(&path).exists(),
        "once the project exists, the view sidecar is written"
    );
}
