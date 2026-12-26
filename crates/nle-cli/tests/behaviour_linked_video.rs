//! Behaviour: a two-video-track multi-cam pair with distinct assets and
//! different source offsets stays timeline-aligned across trim, speed,
//! split and range ops.

mod common;

use common::Sandbox;
use serde_json::Value;

fn project(s: &Sandbox) -> Value {
    serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json")
}

fn clips(project: &Value, track: usize) -> Vec<Value> {
    project["sequences"][0]["timeline"]["tracks"][track]["segments"]
        .as_array()
        .expect("segments")
        .iter()
        .filter_map(|s| s.get("Clip").cloned())
        .collect()
}

fn field<'a>(clip: &'a Value, key: &str) -> &'a Value {
    clip.get(key)
        .unwrap_or_else(|| panic!("clip lacks {key}: {clip:?}"))
}

fn multicam() -> Sandbox {
    let s = Sandbox::new();
    s.ok(&["init"]);
    // Same timeline duration (4 s), different assets and source in-points.
    s.ok(&[
        "add", "red.mp4", "--track", "1", "--at", "0", "--in", "0", "--out", "4",
    ]);
    s.ok(&["track", "add", "video"]);
    s.ok(&[
        "add",
        "green.mp4",
        "--track",
        "2",
        "--at",
        "0",
        "--in",
        "1",
        "--out",
        "5",
    ]);
    s.ok(&["link", "1", "2"]);
    let p = project(&s);
    assert_eq!(
        field(&clips(&p, 0)[0], "link"),
        field(&clips(&p, 1)[0], "link")
    );
    assert_eq!(field(&clips(&p, 0)[0], "asset_in"), "0/1");
    assert_eq!(field(&clips(&p, 1)[0], "asset_in"), "1/1");
    s
}

#[test]
fn multicam_trims_map_to_timeline_position_and_keep_alignment() {
    let s = multicam();
    // Head trim to 1 s: each member advances its own source by 1 s.
    s.ok(&["trim-in", "--at", "1", "--ripple"]);
    let p = project(&s);
    assert_eq!(field(&clips(&p, 0)[0], "asset_in"), "1/1");
    assert_eq!(field(&clips(&p, 1)[0], "asset_in"), "2/1");
    assert_eq!(field(&clips(&p, 0)[0], "asset_out"), "4/1");
    assert_eq!(field(&clips(&p, 1)[0], "asset_out"), "5/1");
    // One undo restores both members' exact source spans.
    s.ok(&["undo"]);
    let p = project(&s);
    assert_eq!(field(&clips(&p, 0)[0], "asset_in"), "0/1");
    assert_eq!(field(&clips(&p, 1)[0], "asset_in"), "1/1");

    // Tail trim to 3 s: each member's own out-point lands on the same edge.
    s.ok(&["trim-out", "--at", "3", "--ripple"]);
    let p = project(&s);
    assert_eq!(field(&clips(&p, 0)[0], "asset_out"), "3/1");
    assert_eq!(field(&clips(&p, 1)[0], "asset_out"), "4/1");
    assert_eq!(field(&clips(&p, 0)[0], "asset_in"), "0/1");
    assert_eq!(field(&clips(&p, 1)[0], "asset_in"), "1/1");
    s.ok(&["undo"]);
}

#[test]
fn multicam_speed_and_range_ops_stay_in_step() {
    let s = multicam();
    // Retime both angles to 2x; both become 2 s long.
    s.ok(&["speed", "1", "200"]);
    let p = project(&s);
    assert_eq!(field(&clips(&p, 0)[0], "speed"), "2/1");
    assert_eq!(field(&clips(&p, 1)[0], "speed"), "2/1");
    assert_eq!(field(&clips(&p, 0)[0], "asset_in"), "0/1");
    assert_eq!(field(&clips(&p, 1)[0], "asset_in"), "1/1");
    s.ok(&["undo"]);
    let p = project(&s);
    assert_eq!(field(&clips(&p, 0)[0], "speed"), "1/1");
    assert_eq!(field(&clips(&p, 1)[0], "speed"), "1/1");

    // A lifted range removes both angles' 4 s span into gaps together.
    s.ok(&[
        "delete",
        "--from-seg",
        "0",
        "--to-seg",
        "0",
        "--track",
        "1",
        "--lift",
    ]);
    let p = project(&s);
    for ti in 0..2 {
        let segs = p["sequences"][0]["timeline"]["tracks"][ti]["segments"]
            .as_array()
            .expect("segments");
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0]["Gap"]["duration"], "4/1", "track {ti}");
    }
    s.ok(&["undo"]);
    let p = project(&s);
    assert_eq!(clips(&p, 0).len(), 1);
    assert_eq!(clips(&p, 1).len(), 1);

    // Extract removes both angles and leaves an empty, aligned timeline.
    s.ok(&["delete", "--from-seg", "0", "--to-seg", "0", "--track", "1"]);
    let p = project(&s);
    assert!(clips(&p, 0).is_empty() && clips(&p, 1).is_empty());
    s.ok(&["undo"]);
}

#[test]
fn multicam_split_cuts_both_angles_with_aligned_group_ids() {
    let s = multicam();
    s.ok(&["split", "--at", "2", "--track", "1"]);
    let p = project(&s);
    let left = (clips(&p, 0)[0].clone(), clips(&p, 1)[0].clone());
    let right = (clips(&p, 0)[1].clone(), clips(&p, 1)[1].clone());
    assert_eq!(field(&left.0, "asset_out"), "2/1");
    assert_eq!(field(&left.1, "asset_out"), "3/1");
    assert_eq!(field(&right.0, "asset_in"), "2/1");
    assert_eq!(field(&right.1, "asset_in"), "3/1");
    let old = field(&left.0, "link").clone();
    let new = field(&right.0, "link").clone();
    assert_eq!(old, *field(&left.1, "link"));
    assert_eq!(new, *field(&right.1, "link"));
    assert_ne!(old, new, "each split pair gets its own link id");
    assert_ne!(field(&left.0, "id"), field(&right.0, "id"));
    // A later trim on the right pair leaves the left pair untouched.
    let right_id = field(&right.0, "id").as_u64().unwrap().to_string();
    s.ok(&["trim-out", "--at", "3", "--clip", &right_id, "--ripple"]);
    let p = project(&s);
    assert_eq!(field(&clips(&p, 0)[0], "asset_out"), "2/1");
    assert_eq!(field(&clips(&p, 1)[0], "asset_out"), "3/1");
    assert_eq!(field(&clips(&p, 0)[1], "asset_out"), "3/1");
    assert_eq!(field(&clips(&p, 1)[1], "asset_out"), "4/1");
    s.ok(&["undo"]);
    s.ok(&["undo"]);
    let p = project(&s);
    assert_eq!(clips(&p, 0).len(), 1);
    assert_eq!(clips(&p, 1).len(), 1);
}

#[test]
fn linked_extend_shorter_member_does_not_delete() {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&[
        "add", "red.mp4", "--track", "1", "--at", "2", "--in", "0", "--out", "5",
    ]);
    s.ok(&["track", "add", "video"]);
    s.ok(&[
        "add",
        "green.mp4",
        "--track",
        "2",
        "--at",
        "2",
        "--in",
        "0",
        "--out",
        "2",
    ]);
    s.ok(&["track", "add", "video"]);
    s.ok(&[
        "add", "blue.mp4", "--track", "3", "--at", "2", "--in", "0", "--out", "5",
    ]);
    s.ok(&["link", "1", "2", "3"]);
    let before = project(&s);
    let err = s.err(&["extend", "--clip", "1", "--edge", "in", "--to", "4.5"]);
    assert!(err.contains("would be deleted"), "{err}");
    let after = project(&s);
    for ti in 0..3 {
        assert_eq!(
            clips(&after, ti),
            clips(&before, ti),
            "track {ti} unchanged"
        );
    }
}
