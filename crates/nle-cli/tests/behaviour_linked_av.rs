//! Behaviour: explicit linked A/V pairs — add, link, trim, ripple delete,
//! speed, partial range split, unlink and one-entry undo.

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

fn clip_field<'a>(clip: &'a Value, key: &str) -> &'a Value {
    clip.get(key)
        .unwrap_or_else(|| panic!("clip lacks {key}: {clip:?}"))
}

fn has_link(clip: &Value) -> bool {
    clip.get("link").is_some_and(|v| !v.is_null())
}

#[test]
fn linked_add_trim_delete_speed_unlink_and_undo() {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&["track", "add", "audio"]);
    s.ok(&["add", "red.mp4", "--linked", "--in", "0", "--out", "4"]);

    let p = project(&s);
    let v = clips(&p, 0);
    let a = clips(&p, 1);
    assert_eq!((v.len(), a.len()), (1, 1), "one clip on each track");
    let link = clip_field(&v[0], "link").clone();
    assert_eq!(link, *clip_field(&a[0], "link"), "same link id");
    assert_eq!(link, 1);
    assert_eq!(clip_field(&v[0], "asset_out"), "4/1");
    assert_eq!(clip_field(&a[0], "asset_out"), "4/1");

    // One undo removes both inserted clips; redo brings the pair back.
    s.ok(&["undo"]);
    let p = project(&s);
    assert!(clips(&p, 0).is_empty() && clips(&p, 1).is_empty());
    s.ok(&["redo"]);
    let p = project(&s);
    assert_eq!((clips(&p, 0).len(), clips(&p, 1).len()), (1, 1));

    // Trim-in with ripple trims both members to the same timeline edge.
    let v_id = clip_field(&clips(&p, 0)[0], "id")
        .as_u64()
        .unwrap()
        .to_string();
    s.ok(&["trim-in", "--at", "1", "--clip", &v_id, "--ripple"]);
    let p = project(&s);
    assert_eq!(clip_field(&clips(&p, 0)[0], "asset_in"), "1/1");
    assert_eq!(clip_field(&clips(&p, 1)[0], "asset_in"), "1/1");
    assert_eq!(
        clip_field(&clips(&p, 0)[0], "link"),
        clip_field(&clips(&p, 1)[0], "link")
    );
    s.ok(&["undo"]);
    assert_eq!(clip_field(&clips(&project(&s), 0)[0], "asset_in"), "0/1");

    // Speed applies to both members as one undo entry.
    let p = project(&s);
    let v_id = clip_field(&clips(&p, 0)[0], "id")
        .as_u64()
        .unwrap()
        .to_string();
    s.ok(&["speed", &v_id, "200"]);
    let p = project(&s);
    assert_eq!(clip_field(&clips(&p, 0)[0], "speed"), "2/1");
    assert_eq!(clip_field(&clips(&p, 1)[0], "speed"), "2/1");
    s.ok(&["undo"]);
    let p = project(&s);
    assert_eq!(clip_field(&clips(&p, 0)[0], "speed"), "1/1");
    assert_eq!(clip_field(&clips(&p, 1)[0], "speed"), "1/1");

    // Ripple delete of one member removes the whole pair in one entry.
    let v_id = clip_field(&clips(&p, 0)[0], "id")
        .as_u64()
        .unwrap()
        .to_string();
    s.ok(&["delete", "--clip", &v_id, "--ripple"]);
    let p = project(&s);
    assert!(clips(&p, 0).is_empty() && clips(&p, 1).is_empty());
    s.ok(&["undo"]);
    let p = project(&s);
    assert_eq!((clips(&p, 0).len(), clips(&p, 1).len()), (1, 1));

    // Unlink a two-member group detaches both; a later edit stays local.
    let p = project(&s);
    let v_id = clip_field(&clips(&p, 0)[0], "id")
        .as_u64()
        .unwrap()
        .to_string();
    s.ok(&["unlink", "--clip", &v_id]);
    let p = project(&s);
    assert!(!has_link(&clips(&p, 0)[0]));
    assert!(!has_link(&clips(&p, 1)[0]));
    s.ok(&["trim-in", "--at", "1", "--clip", &v_id]);
    let p = project(&s);
    assert_eq!(clip_field(&clips(&p, 0)[0], "asset_in"), "1/1");
    assert_eq!(
        clip_field(&clips(&p, 1)[0], "asset_in"),
        "0/1",
        "audio stays local"
    );
}

#[test]
fn existing_clips_link_and_a_larger_group_unlinks_one_member() {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&["track", "add", "audio"]);
    s.ok(&["track", "add", "video"]);
    s.ok(&["add", "red.mp4", "--track", "1", "--in", "0", "--out", "2"]);
    s.ok(&[
        "add", "red.mp4", "--track", "2", "--at", "0", "--in", "0", "--out", "2",
    ]);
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
        "2",
    ]);
    let p = project(&s);
    let v1 = clip_field(&clips(&p, 0)[0], "id")
        .as_u64()
        .unwrap()
        .to_string();
    let a1 = clip_field(&clips(&p, 1)[0], "id")
        .as_u64()
        .unwrap()
        .to_string();
    let v2 = clip_field(&clips(&p, 2)[0], "id")
        .as_u64()
        .unwrap()
        .to_string();
    s.ok(&["link", &v1, &a1, &v2]);
    let p = project(&s);
    let link = clip_field(&clips(&p, 0)[0], "link").clone();
    assert_eq!(link, *clip_field(&clips(&p, 1)[0], "link"));
    assert_eq!(link, *clip_field(&clips(&p, 2)[0], "link"));
    s.ok(&["unlink", "--clip", &a1]);
    let p = project(&s);
    assert_eq!(
        clip_field(&clips(&p, 0)[0], "link"),
        clip_field(&clips(&p, 2)[0], "link")
    );
    assert!(
        !has_link(&clips(&p, 1)[0]),
        "only the unlinked member detached"
    );
    // A trim on the unlinked member stays local.
    s.ok(&["trim-in", "--at", "1", "--clip", &a1, "--ripple"]);
    let p = project(&s);
    assert_eq!(clip_field(&clips(&p, 1)[0], "asset_in"), "1/1");
    assert_eq!(clip_field(&clips(&p, 0)[0], "asset_in"), "0/1");
    assert_eq!(clip_field(&clips(&p, 2)[0], "asset_in"), "0/1");
}

#[test]
fn partial_range_lift_splits_every_member_and_preserves_outside() {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "2"]);
    s.ok(&["add", "green.mp4", "--at", "2", "--in", "0", "--out", "2"]);
    s.ok(&["track", "add", "audio"]);
    s.ok(&[
        "add", "red.mp4", "--track", "2", "--at", "0", "--in", "0", "--out", "4",
    ]);
    s.ok(&["link", "1", "3"]);
    let before = project(&s);
    let before_v2 = clips(&before, 0)[1].clone();

    // Lift the base's first clip (0-2): the linked 0-4 audio clip is split
    // at 2 and only 0-2 becomes a gap; 2-4 stays the same source material.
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
    let v1 = p["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .unwrap();
    assert_eq!(v1.len(), 2);
    assert!(v1[0].get("Gap").is_some(), "base clip became a gap");
    assert_eq!(
        v1[1]["Clip"], before_v2,
        "outside material stays byte-identical"
    );
    let a = p["sequences"][0]["timeline"]["tracks"][1]["segments"]
        .as_array()
        .unwrap();
    assert_eq!(a.len(), 2);
    assert_eq!(a[0]["Gap"]["duration"], "2/1");
    assert_eq!(a[1]["Clip"]["asset_in"], "2/1");
    assert_eq!(a[1]["Clip"]["asset_out"], "4/1");
    assert!(
        !has_link(&a[1]["Clip"]),
        "a single surviving piece is unlinked"
    );

    // Extract (ripple) removes the same inside span and joins nothing across
    // the source discontinuity.
    s.ok(&["undo"]);
    s.ok(&["delete", "--from-seg", "0", "--to-seg", "0", "--track", "1"]);
    let p = project(&s);
    let a = p["sequences"][0]["timeline"]["tracks"][1]["segments"]
        .as_array()
        .unwrap();
    assert_eq!(a.len(), 1);
    assert_eq!(a[0]["Clip"]["asset_in"], "2/1");
    assert_eq!(a[0]["Clip"]["asset_out"], "4/1");
    s.ok(&["undo"]);
    let p = project(&s);
    assert_eq!(clip_field(&clips(&p, 1)[0], "asset_out"), "4/1");
    assert_eq!(
        clip_field(&clips(&p, 1)[0], "link"),
        clip_field(&clips(&p, 0)[0], "link")
    );
}
