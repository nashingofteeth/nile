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

/// Base red 0–2 / green 2–4 / blue 4–6 plus an A2 track with the same three
/// source spans, so media alignment can be asserted by comparing clip sources.
fn aligned_a2_project(s: &Sandbox) {
    s.local_base();
    s.ok(&["track", "add", "audio"]);
    for (file, at) in [("red.mp4", "0"), ("green.mp4", "2"), ("blue.mp4", "4")] {
        s.ok(&[
            "add", file, "--track", "2", "--at", at, "--in", "0", "--out", "2",
        ]);
    }
}

fn clip_sources(project: &Value, track: usize) -> Vec<(u64, String, String)> {
    segments(project, track)
        .iter()
        .filter_map(|segment| {
            segment.get("Clip").map(|clip| {
                (
                    clip["asset"].as_u64().expect("asset id"),
                    clip["asset_in"].as_str().expect("asset_in").to_string(),
                    clip["asset_out"].as_str().expect("asset_out").to_string(),
                )
            })
        })
        .collect()
}

#[test]
fn ripple_trims_keep_matching_sources_on_a2() {
    let s = Sandbox::new();
    aligned_a2_project(&s);
    let before: Value = serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    let original = clip_sources(&before, 1);
    assert_eq!(
        clip_sources(&before, 0),
        original,
        "the fixture tracks start source-aligned"
    );

    // Head trim at 1 s removes the first second of red on both tracks.
    s.ok(&["trim-in", "--at", "1", "--ripple"]);
    let head: Value = serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    assert_eq!(
        clip_sources(&head, 1),
        clip_sources(&head, 0),
        "A2 keeps V1's source spans after a head trim"
    );
    assert_eq!(
        clip_sources(&head, 1)[0].1,
        "1/1",
        "the trimmed head advanced the source in"
    );
    s.ok(&["undo"]);
    let undone: Value = serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    assert_eq!(
        clip_sources(&undone, 1),
        original,
        "one undo restores both tracks' sources"
    );

    // Tail trim at 3 s removes the last second of green on both tracks.
    s.ok(&["trim-out", "--at", "3", "--ripple"]);
    let tail: Value = serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    assert_eq!(
        clip_sources(&tail, 1),
        clip_sources(&tail, 0),
        "A2 keeps V1's source spans after a tail trim"
    );
    assert_eq!(
        clip_sources(&tail, 1)[1].2,
        "1/1",
        "the trimmed tail pulled the source out back"
    );
    s.ok(&["undo"]);
    let undone: Value = serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    assert_eq!(
        clip_sources(&undone, 1),
        original,
        "one undo restores the tail trim"
    );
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

#[test]
fn a_split_leaves_the_aligned_a2_track_byte_identical() {
    let s = Sandbox::new();
    aligned_a2_project(&s);
    let before: Value = serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    let original = segments(&before, 1);
    s.ok(&["split", "--at", "1"]);
    let after: Value = serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    assert!(
        clip_sources(&after, 0).len() > clip_sources(&before, 0).len(),
        "the base clip split"
    );
    assert_eq!(
        segments(&after, 1),
        original,
        "split does not change length, so the follower stays put"
    );
    s.ok(&["undo"]);
    let undone: Value = serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    assert_eq!(segments(&undone, 0), segments(&before, 0));
}

#[test]
fn a_ripple_paste_ripples_the_a2_track_by_the_pasted_span() {
    let s = Sandbox::new();
    aligned_a2_project(&s);
    s.ok(&["yank", "--clip", "1"]);
    s.ok(&["paste", "--at", "1", "--ripple"]);
    let after: Value = serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    let base = &after["sequences"][0]["timeline"]["tracks"][0]["segments"];
    let audio = &after["sequences"][0]["timeline"]["tracks"][1]["segments"];
    assert_eq!(
        base.as_array().unwrap().len(),
        audio.as_array().unwrap().len(),
        "the pasted clip inserts the same gap on the synced track"
    );
    let audio = audio.as_array().unwrap();
    assert!(
        audio
            .iter()
            .any(|seg| matches!(seg.get("Gap"), Some(gap) if gap["duration"] == "2/1")),
        "the follower gains the 2 s pasted pause: {audio:?}"
    );
    s.ok(&["undo"]);
}

#[test]
fn a_range_lift_leaves_the_a2_track_unchanged() {
    let s = Sandbox::new();
    aligned_a2_project(&s);
    let before: Value = serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    let audio_before = segments(&before, 1);
    s.ok(&["delete", "--from-seg", "0", "--to-seg", "0", "--lift"]);
    let after: Value = serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    assert_eq!(
        segments(&after, 1),
        audio_before,
        "a lift preserves length, so the synced follower does not move"
    );
    assert!(
        matches!(segments(&after, 0).first(), Some(seg) if seg.get("Gap").is_some()),
        "the base range became a gap: {:?}",
        segments(&after, 0)
    );
    s.ok(&["undo"]);
    let undone: Value = serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    assert_eq!(segments(&undone, 0), segments(&before, 0));
}
