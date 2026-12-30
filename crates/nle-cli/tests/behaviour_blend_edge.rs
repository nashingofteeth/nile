//! Behaviour: inserts and pastes at black-sided blend edges re-anchor or
//! refuse with typed errors, preserving full-fade ownership and annotations.

mod common;

use common::*;

#[test]
fn adding_a_clip_at_a_fade_far_edge_reanchors_or_refuses() {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&[
        "add", "red.mp4", "--track", "1", "--at", "0", "--in", "0", "--out", "2",
    ]);
    s.ok(&[
        "transition",
        "fade",
        "--track",
        "1",
        "--at",
        "2",
        "--frames",
        "30",
    ]);
    let project = |s: &Sandbox| -> serde_json::Value {
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json")
    };
    let before = project(&s);
    let segments = before["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .expect("segments");
    assert_eq!(segments.len(), 2, "{segments:?}");
    assert!(segments[1].get("Transition").is_some(), "{segments:?}");

    // A clip with a 1 s pre-roll supplies the fade's new b side.
    s.ok(&[
        "add",
        "green.mp4",
        "--track",
        "1",
        "--at",
        "2",
        "--in",
        "1",
        "--out",
        "2",
    ]);
    let p = project(&s);
    let segments = p["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .expect("segments");
    assert_eq!(segments.len(), 3, "{segments:?}");
    assert_eq!(segments[1]["Transition"]["dur"], "1/1");
    assert_eq!(segments[2]["Clip"]["asset_in"], "1/1");
    s.export("fade-tail-insert.mp4");
    s.assert_dur("fade-tail-insert.mp4", 3.0, "the fade plus new clip");
    s.assert_px("fade-tail-insert.mp4", 0.5, RED, "early red");
    s.assert_px("fade-tail-insert.mp4", 2.5, GREEN, "late green");

    // A clip without pre-roll refuses with a typed error, not an invariant panic.
    s.ok(&["undo"]);
    let before = project(&s);
    let err = s.err(&[
        "add",
        "green.mp4",
        "--track",
        "1",
        "--at",
        "2",
        "--in",
        "0",
        "--out",
        "1",
    ]);
    assert!(err.contains("material before its in-point"), "{err}");
    assert_eq!(
        project(&s),
        before,
        "refused add leaves the project unchanged"
    );
}

#[test]
fn adding_at_an_owned_fade_edge_refuses_and_keeps_annotation() {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&[
        "add", "red.mp4", "--track", "1", "--at", "0", "--in", "0", "--out", "2",
    ]);
    s.ok(&["gap", "--track", "1", "--at", "2", "--frames", "30"]);
    s.ok(&[
        "add",
        "green.mp4",
        "--track",
        "1",
        "--at",
        "3",
        "--in",
        "0",
        "--out",
        "2",
    ]);
    s.ok(&[
        "add", "blue.mp4", "--track", "1", "--at", "5", "--in", "0", "--out", "2",
    ]);
    s.ok(&["annotation", "add", "pin", "--timeline", "--at", "4"]);
    s.ok(&[
        "transition",
        "fade",
        "--track",
        "1",
        "--at",
        "3",
        "--frames",
        "60",
    ]);
    let project = |s: &Sandbox| -> serde_json::Value {
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json")
    };
    let before = project(&s);
    let err = s.err(&[
        "add",
        "green.mp4",
        "--track",
        "1",
        "--at",
        "5",
        "--in",
        "4",
        "--out",
        "5",
    ]);
    assert!(err.contains("whole span"), "{err}");
    assert_eq!(project(&s), before, "owned fade and annotation stay intact");
    let segments = before["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .expect("segments");
    assert_eq!(
        segments[2]["Transition"]["b"]["Clip"]["owner"], 2,
        "{segments:?}"
    );
}
