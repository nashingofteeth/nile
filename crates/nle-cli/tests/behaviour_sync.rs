//! Behaviour: a non-base track can opt out of the master sequence's ripple.

mod common;

use common::{P, Sandbox};
use serde_json::{Value, json};

/// Two video tracks; track 1 is the base. Returns the project JSON.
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

fn with_sync(s: &Sandbox, mut project: Value, sync: bool) -> Value {
    project["sequences"][0]["timeline"]["tracks"][1]["sync"] = json!(sync);
    s.write(P, &serde_json::to_string(&project).expect("project json"));
    project
}

#[test]
fn the_default_sync_track_ripples_with_the_base() {
    let s = Sandbox::new();
    let project = with_sync(&s, two_track_project(&s), true);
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
fn a_sync_off_track_keeps_its_own_time() {
    let s = Sandbox::new();
    let project = with_sync(&s, two_track_project(&s), false);
    let before = segments(&project, 1);
    s.ok(&["gap", "--at", "1", "--frames", "30"]);
    let after: Value = serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    assert_eq!(
        segments(&after, 1),
        before,
        "the opted-out track stays local"
    );
}
