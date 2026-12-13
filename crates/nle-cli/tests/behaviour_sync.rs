//! Behaviour: a non-base track can opt out of the master sequence's ripple.

mod common;

use common::Sandbox;
use serde_json::Value;

/// Two video tracks; track 1 is the base.
fn two_track_project(s: &Sandbox) -> Value {
    s.base();
    s.ok(&["track", "add", "video"]);
    s.ok(&["add", "green.mp4", "--track", "2"]);
    serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json")
}

fn segments(project: &Value, track: usize) -> Vec<Value> {
    project["sequences"][0]["timeline"]["tracks"][track]["segments"]
        .as_array()
        .cloned()
        .expect("segments")
}

#[test]
fn the_default_sync_track_ripples_with_the_base() {
    let s = Sandbox::new();
    let project = two_track_project(&s);
    let before = segments(&project, 1);
    s.ok(&["gap", "--at", "1", "--frames", "30"]);
    let after: Value = serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    assert_ne!(
        segments(&after, 1),
        before,
        "the default track follows the base ripple"
    );
}

#[test]
fn the_cli_toggle_keeps_the_overlay_local() {
    let s = Sandbox::new();
    let _ = two_track_project(&s);
    s.ok(&["track", "sync", "2", "off"]);
    let project: Value = serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    let before = segments(&project, 1);
    s.ok(&["gap", "--at", "1", "--frames", "30"]);
    let after: Value = serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    assert_eq!(
        segments(&after, 1),
        before,
        "the opted-out track stays local"
    );
}

#[test]
fn the_master_refuses_the_toggle() {
    let s = Sandbox::new();
    let _ = two_track_project(&s);
    let error = s.err(&["track", "sync", "1", "off"]);
    assert!(error.contains("master"), "{error}");
}
