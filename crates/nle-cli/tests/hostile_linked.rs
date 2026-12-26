//! Hostile linked-group inputs: dangling/same-track link ids, duplicate or
//! single link members, insufficient media at a linked edge, and base-track
//! sync landing exactly once.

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

fn edit_json(s: &Sandbox, edit: impl FnOnce(&mut Value)) {
    let mut v: Value = serde_json::from_str(&s.read(common::P)).expect("project json");
    edit(&mut v);
    s.write(common::P, &serde_json::to_string_pretty(&v).unwrap());
}

#[test]
fn dangling_and_same_track_links_are_refused_on_load() {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&["track", "add", "audio"]);
    s.ok(&["add", "red.mp4", "--linked", "--in", "0", "--out", "2"]);
    let good = s.read(common::P);

    // Only one clip still carries link #1: dangling group.
    let mut dangling: Value = serde_json::from_str(&good).unwrap();
    dangling["sequences"][0]["timeline"]["tracks"][1]["segments"] = serde_json::json!([]);
    s.write(common::P, &serde_json::to_string_pretty(&dangling).unwrap());
    let err = s.err(&["show"]);
    assert!(err.contains("dangling link id"), "{err}");

    // Two clips on the same track sharing one link id.
    s.write(common::P, &good);
    s.ok(&["unlink", "--clip", "1"]);
    s.ok(&["add", "green.mp4", "--at", "2", "--in", "0", "--out", "2"]);
    edit_json(&s, |p| {
        let segs = p["sequences"][0]["timeline"]["tracks"][0]["segments"]
            .as_array_mut()
            .unwrap();
        segs[0]["Clip"]["link"] = serde_json::json!(7);
        segs[1]["Clip"]["link"] = serde_json::json!(7);
    });
    let err = s.err(&["show"]);
    assert!(err.contains("same track"), "{err}");

    // Zero is not a valid LinkId (NonZeroU32 rejects it at parse time).
    edit_json(&s, |p| {
        p["sequences"][0]["timeline"]["tracks"][0]["segments"][0]["Clip"]["link"] =
            serde_json::json!(0);
    });
    let err = s.err(&["show"]);
    assert!(!err.is_empty(), "link 0 must be refused");
}

#[test]
fn link_refuses_single_duplicate_and_same_track_members() {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "2"]);
    s.ok(&["add", "green.mp4", "--at", "2", "--in", "0", "--out", "2"]);
    let single = s.err(&["link", "1"]);
    assert!(single.contains("two or more"), "{single}");
    let dup = s.err(&["link", "--clip", "1", "--clip", "1"]);
    assert!(dup.contains("listed twice"), "{dup}");
    let same = s.err(&["link", "1", "2"]);
    assert!(same.contains("same track"), "{same}");
    // Neither refusal changed the project.
    let p = project(&s);
    assert!(!clips(&p, 0).iter().any(|c| c.get("link").is_some()));
    assert!(s.ok(&["show"]).contains("2 clip(s)"));
}

#[test]
fn a_linked_edge_without_source_handle_refuses_the_whole_group() {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&[
        "add", "red.mp4", "--track", "1", "--at", "0", "--in", "0", "--out", "2",
    ]);
    s.ok(&["track", "add", "video"]);
    // Same timeline span (2 s) but only 2 s of source handle remains in green.
    s.ok(&[
        "add",
        "green.mp4",
        "--track",
        "2",
        "--at",
        "0",
        "--in",
        "3",
        "--out",
        "5",
    ]);
    s.ok(&["link", "1", "2"]);
    s.ok(&["gap", "--at", "2", "--frames", "30", "--track", "1"]);
    s.ok(&["gap", "--at", "2", "--frames", "30", "--track", "2"]);
    let before = project(&s);
    // Trimming the gap extends both linked tails by 0.5 s; green lacks the
    // handle past its 5 s media, so red must not move either.
    let err = s.err(&["trim-in", "--at", "2.5", "--track", "1"]);
    assert!(err.contains("cannot extend clip #2"), "{err}");
    let after = project(&s);
    assert_eq!(clips(&after, 0), clips(&before, 0));
    assert_eq!(clips(&after, 1), clips(&before, 1));
    assert_eq!(field(&clips(&after, 0)[0], "asset_out"), "2/1");
    assert_eq!(field(&clips(&after, 1)[0], "asset_out"), "5/1");
}

#[test]
fn a_base_track_link_is_synced_once_for_video_and_audio() {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&["add", "red.mp4", "--track", "1", "--in", "0", "--out", "4"]);
    s.ok(&["track", "add", "audio"]);
    s.ok(&[
        "add", "red.mp4", "--track", "2", "--at", "0", "--in", "0", "--out", "4",
    ]);
    s.ok(&["track", "add", "video"]);
    s.ok(&[
        "add",
        "green.mp4",
        "--track",
        "3",
        "--at",
        "0",
        "--in",
        "0",
        "--out",
        "4",
    ]);
    s.ok(&["link", "1", "2"]);
    s.ok(&["trim-out", "--at", "3", "--ripple", "--track", "1"]);
    let p = project(&s);
    for ti in 0..3 {
        let c = clips(&p, ti);
        assert_eq!(c.len(), 1, "track {ti} has one clip");
        assert_eq!(field(&c[0], "asset_out"), "3/1", "track {ti}");
    }
    // The linked audio track lost no extra span (no gap/removal double-shift).
    let audio = p["sequences"][0]["timeline"]["tracks"][1]["segments"]
        .as_array()
        .unwrap();
    assert_eq!(audio.len(), 1);
    assert!(audio[0].get("Gap").is_none());
    s.ok(&["undo"]);
    let p = project(&s);
    for ti in 0..3 {
        assert_eq!(field(&clips(&p, ti)[0], "asset_out"), "4/1");
    }

    // The same once-only sync for a base video + overlay video pair.
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&["add", "red.mp4", "--track", "1", "--in", "0", "--out", "4"]);
    s.ok(&["track", "add", "video"]);
    s.ok(&[
        "add",
        "green.mp4",
        "--track",
        "2",
        "--at",
        "0",
        "--in",
        "0",
        "--out",
        "4",
    ]);
    s.ok(&["link", "1", "2"]);
    s.ok(&["trim-out", "--at", "3", "--ripple", "--track", "1"]);
    let p = project(&s);
    assert_eq!(clips(&p, 0).len(), 1);
    assert_eq!(clips(&p, 1).len(), 1);
    assert_eq!(field(&clips(&p, 0)[0], "asset_out"), "3/1");
    assert_eq!(field(&clips(&p, 1)[0], "asset_out"), "3/1");
}

#[test]
fn old_project_and_history_formats_refuse_v33_and_v36() {
    let s = Sandbox::new();
    s.ok(&["init"]);
    let mut v: Value = serde_json::from_str(&s.read(common::P)).unwrap();
    assert_eq!(v["version"], 34);
    v["version"] = serde_json::json!(33);
    s.write(common::P, &serde_json::to_string_pretty(&v).unwrap());
    let old = s.err(&["show"]);
    assert!(
        old.contains("project version 33 is not supported") && old.contains("v34"),
        "{old}"
    );
    s.ok(&["init", "--force"]);
    let history = s.state_dir().join("history.json");
    std::fs::create_dir_all(history.parent().unwrap()).unwrap();
    std::fs::write(&history, r#"{"version":36,"stacks":{}}"#).unwrap();
    let old_hist = s.err(&["history"]);
    assert!(
        old_hist.contains("history version 36 unsupported") && old_hist.contains("v37"),
        "{old_hist}"
    );
}

#[test]
fn split_all_partial_linked_group_stays_valid() {
    let s = Sandbox::new();
    s.ok(&["init"]);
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
        "1",
        "--in",
        "0",
        "--out",
        "2",
    ]);
    s.ok(&["link", "1", "2"]);
    s.ok(&["split-all", "--at", "0.5"]);
    let p = project(&s);
    let left = clips(&p, 0);
    let right = clips(&p, 0);
    assert_eq!(left.len(), 2, "base split into two pieces");
    assert_eq!(right.len(), 2);
    assert!(
        left[0].get("link").is_some(),
        "left remains in the group with track 2"
    );
    assert!(
        clips(&p, 1)[0].get("link").is_some(),
        "unsplit partner keeps the group"
    );
    assert!(
        clips(&p, 0)[1].get("link").is_none(),
        "the lone right piece is unlinked, not dangling"
    );
    assert!(s.ok(&["show"]).contains("3 clip(s)"));
}

#[test]
fn range_delete_with_offset_partner_keeps_groups_valid() {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&[
        "add", "red.mp4", "--track", "1", "--at", "0", "--in", "0", "--out", "2",
    ]);
    s.ok(&["track", "add", "audio"]);
    s.ok(&[
        "add",
        "green.mp4",
        "--track",
        "2",
        "--at",
        "4",
        "--in",
        "0",
        "--out",
        "2",
    ]);
    s.ok(&["link", "1", "2"]);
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
    let base = p["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .unwrap();
    assert_eq!(base.len(), 1);
    assert_eq!(base[0]["Gap"]["duration"], "2/1");
    let audio = clips(&p, 1);
    assert_eq!(audio.len(), 1);
    assert_eq!(field(&audio[0], "asset_in"), "0/1");
    assert_eq!(field(&audio[0], "asset_out"), "2/1");
    assert!(
        audio[0].get("link").is_none(),
        "offset survivor is unlinked"
    );
    assert!(s.ok(&["show"]).contains("1 clip(s)"));
}

#[test]
fn range_extract_base_syncs_offset_unlinked_survivor() {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&[
        "add", "red.mp4", "--track", "1", "--at", "0", "--in", "0", "--out", "2",
    ]);
    s.ok(&["track", "add", "audio"]);
    s.ok(&[
        "add",
        "green.mp4",
        "--track",
        "2",
        "--at",
        "4",
        "--in",
        "0",
        "--out",
        "2",
    ]);
    s.ok(&["link", "1", "2"]);
    s.ok(&["delete", "--from-seg", "0", "--to-seg", "0", "--track", "1"]);
    let p = project(&s);
    assert!(clips(&p, 0).is_empty());
    let track = p["sequences"][0]["timeline"]["tracks"][1]["segments"]
        .as_array()
        .unwrap();
    assert_eq!(
        track.len(),
        2,
        "offset survivor stays at 4..6 shifted by base sync"
    );
    assert_eq!(
        track[0]["Gap"]["duration"], "2/1",
        "leading gap lost base's 2 s"
    );
    let audio = clips(&p, 1);
    assert_eq!(audio.len(), 1);
    assert_eq!(field(&audio[0], "asset_in"), "0/1");
    assert_eq!(field(&audio[0], "asset_out"), "2/1");
    assert!(audio[0].get("link").is_none());
}
