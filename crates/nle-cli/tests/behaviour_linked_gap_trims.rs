//! Behaviour: linked non-ripple gap-edge trims use one snapped edge per
//! member gap, allowing compatible differing gap lengths and refusing a
//! mismatched gap layout before editing.

mod common;

use common::Sandbox;
use serde_json::Value;

fn project(s: &Sandbox) -> Value {
    serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json")
}

fn segments(project: &Value, track: usize) -> Vec<Value> {
    project["sequences"][0]["timeline"]["tracks"][track]["segments"]
        .as_array()
        .expect("segments")
        .clone()
}

fn clip_ids(s: &Sandbox, track: usize) -> Vec<String> {
    segments(&project(s), track)
        .iter()
        .filter_map(|seg| seg.get("Clip"))
        .map(|clip| clip["id"].as_u64().expect("clip id").to_string())
        .collect()
}

fn linked_gaps(track2_prev: &str, track2_gap_frames: &str) -> Sandbox {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&[
        "add", "red.mp4", "--track", "1", "--at", "0", "--in", "0", "--out", "1",
    ]);
    s.ok(&["gap", "--track", "1", "--at", "1", "--frames", "90"]);
    s.ok(&[
        "add", "red.mp4", "--track", "1", "--at", "4", "--in", "2", "--out", "4",
    ]);
    s.ok(&["track", "add", "video"]);
    s.ok(&[
        "add",
        "red.mp4",
        "--track",
        "2",
        "--at",
        "0",
        "--in",
        "0",
        "--out",
        track2_prev,
    ]);
    s.ok(&[
        "gap",
        "--track",
        "2",
        "--at",
        track2_prev,
        "--frames",
        track2_gap_frames,
    ]);
    s.ok(&[
        "add", "red.mp4", "--track", "2", "--at", "4", "--in", "2", "--out", "4",
    ]);
    let a1 = clip_ids(&s, 0)[1].clone();
    let a2 = clip_ids(&s, 1)[1].clone();
    s.ok(&["link", &a1, &a2]);
    s
}

#[test]
fn linked_gap_trim_out_accepts_compatible_different_gap_lengths_and_undoes() {
    let s = linked_gaps("2", "60");
    let before = project(&s);
    s.ok(&["trim-out", "--track", "1", "--at", "3"]);
    let p = project(&s);
    for track in 0..2 {
        let segs = segments(&p, track);
        assert_eq!(segs.len(), 3, "track {track}: {segs:?}");
        assert_eq!(
            segs[0]["Clip"]["asset_out"],
            if track == 0 { "1/1" } else { "2/1" }
        );
        assert_eq!(
            segs[1]["Gap"]["duration"],
            if track == 0 { "2/1" } else { "1/1" }
        );
        assert_eq!(segs[2]["Clip"]["asset_in"], "1/1", "track {track}");
        assert_eq!(segs[2]["Clip"]["asset_out"], "4/1", "track {track}");
    }
    s.ok(&["undo"]);
    assert_eq!(segments(&project(&s), 0), segments(&before, 0));
    assert_eq!(segments(&project(&s), 1), segments(&before, 1));
}

#[test]
fn linked_gap_trim_refuses_a_mismatched_gap_layout_without_editing() {
    let s = linked_gaps("3", "30");
    let before = project(&s);
    let err = s.err(&["trim-out", "--track", "1", "--at", "2"]);
    assert!(err.contains("gap layout"), "{err}");
    let p = project(&s);
    assert_eq!(segments(&p, 0), segments(&before, 0));
    assert_eq!(segments(&p, 1), segments(&before, 1));
}
