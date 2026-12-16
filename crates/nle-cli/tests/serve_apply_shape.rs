//! `action.apply` reports what it changed: a structural diff, the created
//! ids, clamp warnings and the anchor actually used. Refusals carry a machine
//! `kind`, so an agent need not parse prose.

mod common;

use common::Sandbox;
use common::rpc::{active, call};
use serde_json::{Value, json};

/// Send one request and discard the event notifications queued by the
/// preceding mutation until this id's reply arrives.
fn call_past_events(
    serve: &mut common::Serve,
    id: u64,
    method: &str,
    params: Option<Value>,
) -> Value {
    let mut request = json!({"jsonrpc": "2.0", "id": id, "method": method});
    if let Some(params) = params {
        request["params"] = params;
    }
    serve.send(&request);
    loop {
        let reply = serve.read();
        if reply["id"] == id {
            return reply;
        }
    }
}

#[test]
fn apply_reports_the_diff_created_ids_and_anchor() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");

    let applied = call(
        &mut serve,
        2,
        "action.apply",
        Some(json!({
            "base_revision": revision,
            "actions": [{"action": "split", "track": 0, "at": 1.0}],
            "from": "1/2"
        })),
    );
    let result = &applied["result"];
    assert_eq!(result["changed"], true, "{applied}");
    assert_eq!(result["anchor"], "1/2", "the exact from is reported back");
    assert!(
        result["diff"]["sequences"].is_array(),
        "the structural diff rides the apply reply: {applied}"
    );
    let created = result["created"].as_array().expect("created ids");
    assert_eq!(created.len(), 1, "a split creates one clip: {applied}");

    let show = call_past_events(&mut serve, 3, "project.show", None);
    let segments = active(&show["result"])["timeline"]["tracks"][0]["segments"]
        .as_array()
        .expect("segments");
    let ids: Vec<u64> = segments
        .iter()
        .filter_map(|segment| segment.get("Clip"))
        .filter_map(|clip| clip["id"].as_u64())
        .collect();
    assert!(
        ids.contains(&created[0].as_u64().expect("created id")),
        "the created id names a real clip: {ids:?} vs {created:?}"
    );
}

#[test]
fn invalid_params_carry_a_machine_kind() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");

    let refused = call(
        &mut serve,
        2,
        "action.apply",
        Some(json!({
            "base_revision": revision,
            "actions": [{
                "action": "delete",
                "track": 0,
                "target": {"clip": 999},
                "ripple": false
            }]
        })),
    );
    assert_eq!(refused["error"]["code"], -32602, "{refused}");
    assert_eq!(refused["error"]["data"]["kind"], "clip_not_found");

    let malformed = call(
        &mut serve,
        3,
        "action.apply",
        Some(json!({"base_revision": revision, "actions": []})),
    );
    assert_eq!(malformed["error"]["code"], -32602, "{malformed}");
    assert_eq!(malformed["error"]["data"]["kind"], "empty_batch");
}

#[test]
fn an_explicit_paste_accepts_a_validated_clip_id_and_refuses_a_duplicate() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");
    let show = call(&mut serve, 2, "project.show", None);
    let clip = active(&show["result"])["timeline"]["tracks"][0]["segments"]
        .as_array()
        .expect("segments")
        .iter()
        .find_map(|segment| segment.get("Clip"))
        .expect("the fixture has a clip")
        .clone();

    let mut explicit = clip.clone();
    explicit["id"] = json!(7);
    let applied = call(
        &mut serve,
        3,
        "action.apply",
        Some(json!({
            "base_revision": revision,
            "actions": [{
                "action": "paste",
                "track": 0,
                "at": 1.0,
                "ripple": true,
                "segment": {"Clip": explicit}
            }]
        })),
    );
    let created = applied["result"]["created"]
        .as_array()
        .expect("created ids");
    assert!(
        created.iter().any(|id| id == 7),
        "the explicit id is created: {applied}"
    );
    let revision = applied["result"]["revision"].as_u64().expect("revision");

    let duplicate = call_past_events(
        &mut serve,
        4,
        "action.apply",
        Some(json!({
            "base_revision": revision,
            "actions": [{
                "action": "paste",
                "track": 0,
                "at": 1.0,
                "ripple": true,
                "segment": {"Clip": explicit}
            }]
        })),
    );
    assert_eq!(duplicate["error"]["code"], -32602, "{duplicate}");
    assert_eq!(
        duplicate["error"]["data"]["kind"], "duplicate_segment_id",
        "a used id is refused: {duplicate}"
    );

    let mut assigned = clip;
    assigned["id"] = json!(0);
    let applied = call_past_events(
        &mut serve,
        5,
        "action.apply",
        Some(json!({
            "base_revision": revision,
            "actions": [{
                "action": "paste",
                "track": 0,
                "at": 1.0,
                "ripple": true,
                "segment": {"Clip": assigned}
            }]
        })),
    );
    let created = applied["result"]["created"]
        .as_array()
        .expect("created ids");
    assert!(!created.is_empty(), "{applied}");
    assert!(
        created
            .iter()
            .all(|id| id.as_u64().is_some_and(|id| id != 0)),
        "every created id is freshly assigned: {created:?}"
    );
    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn created_is_in_timeline_order_not_id_order() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");
    let before = call(&mut serve, 2, "project.show", None);
    let before_ids: Vec<u64> = active(&before["result"])["timeline"]["tracks"][0]["segments"]
        .as_array()
        .expect("segments")
        .iter()
        .filter_map(|segment| segment.get("Clip"))
        .filter_map(|clip| clip["id"].as_u64())
        .collect();

    // The later split allocates the smaller id; timeline order must win.
    let applied = call(
        &mut serve,
        3,
        "action.apply",
        Some(json!({
            "base_revision": revision,
            "actions": [
                {"action": "split", "track": 0, "at": 5.0},
                {"action": "split", "track": 0, "at": 1.0}
            ],
            "from": "0/1"
        })),
    );
    let created: Vec<u64> = applied["result"]["created"]
        .as_array()
        .expect("created ids")
        .iter()
        .filter_map(Value::as_u64)
        .collect();
    assert_eq!(created.len(), 2, "{applied}");
    assert!(
        created.iter().all(|id| !before_ids.contains(id)),
        "created ids are new: {created:?} vs {before_ids:?}"
    );

    let after = call_past_events(&mut serve, 4, "project.show", None);
    let ordered: Vec<u64> = active(&after["result"])["timeline"]["tracks"][0]["segments"]
        .as_array()
        .expect("segments")
        .iter()
        .filter_map(|segment| segment.get("Clip"))
        .filter_map(|clip| clip["id"].as_u64())
        .filter(|id| created.contains(id))
        .collect();
    assert_eq!(created, ordered, "created follows timeline order");
    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn preview_reports_the_anchor_but_not_created_ids() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");
    let preview = call(
        &mut serve,
        2,
        "action.preview",
        Some(json!({
            "base_revision": revision,
            "actions": [{"action": "split", "track": 0, "at": 1.0}],
            "from": "1/2"
        })),
    );
    assert_eq!(preview["result"]["anchor"], "1/2", "{preview}");
    assert!(
        preview["result"].get("created").is_none(),
        "preview creates nothing: {preview}"
    );
    assert!(preview["result"]["diff"].is_object(), "{preview}");
    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn a_noop_reports_no_created_ids() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");
    let show = call(&mut serve, 2, "project.show", None);
    let clip = active(&show["result"])["timeline"]["tracks"][0]["segments"]
        .as_array()
        .expect("segments")
        .iter()
        .find_map(|segment| segment.get("Clip"))
        .expect("a clip")
        .clone();
    let id = clip["id"].as_u64().expect("clip id");
    let yanked = call(
        &mut serve,
        3,
        "action.apply",
        Some(json!({
            "base_revision": revision,
            "actions": [{"action": "yank", "track": 0, "target": {"clip": id}}]
        })),
    );
    assert_eq!(yanked["result"]["changed"], false, "{yanked}");
    assert!(
        yanked["result"].get("created").is_none(),
        "a yank creates no segment: {yanked}"
    );
    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn intent_apply_reports_created_ids_and_accepts_a_validated_paste_id() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");
    let show = call(&mut serve, 2, "project.show", None);
    let clip = active(&show["result"])["timeline"]["tracks"][0]["segments"]
        .as_array()
        .expect("segments")
        .iter()
        .find_map(|segment| segment.get("Clip"))
        .expect("a clip")
        .clone();
    let mut hardcoded = clip;
    hardcoded["id"] = json!(7);
    let proposed = call(
        &mut serve,
        3,
        "intent.propose",
        Some(json!({
            "expert": "clip",
            "expert_version": "0.1",
            "sequence": 1,
            "title": "paste",
            "brief": "id guard",
            "actions": [{
                "action": "paste",
                "track": 0,
                "at": 1.0,
                "ripple": true,
                "segment": {"Clip": hardcoded}
            }],
            "base_revision": revision
        })),
    );
    assert!(proposed["result"].is_object(), "{proposed}");
    let id = proposed["result"]["id"].as_u64().expect("intent id");
    let _ = call(
        &mut serve,
        4,
        "intent.approve",
        Some(json!({"id": id, "by": "Human"})),
    );
    let applied = call(
        &mut serve,
        5,
        "intent.apply",
        Some(json!({"id": id, "base_revision": revision})),
    );
    let created = applied["result"]["created"].as_array().expect("created");
    assert!(
        created.iter().any(|id| id == 7),
        "the intent's explicit id is created: {applied}"
    );
    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn a_single_action_protocol_batch_refuses_a_dangling_annotation() {
    let sandbox = Sandbox::new();
    sandbox.base(); // red 0-2, green 2-4, blue 4-6
    sandbox.ok(&["annotation", "add", "pin", "--timeline", "--at", "1.5"]);
    let mut serve = sandbox.serve();
    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");

    let preview = call(
        &mut serve,
        2,
        "action.preview",
        Some(json!({
            "base_revision": revision,
            "actions": [{"action": "split", "track": 0, "at": 1.0}]
        })),
    );
    assert_eq!(preview["error"]["code"], -32602, "{preview}");
    assert_eq!(
        preview["error"]["data"]["kind"], "annotation_invalid",
        "{preview}"
    );
    assert!(
        preview["error"]["message"].as_str().is_some_and(
            |m| m.contains("annotation #1") && m.contains("clip #1 has no media at 1.5")
        ),
        "{preview}"
    );

    let refused = call(
        &mut serve,
        3,
        "action.apply",
        Some(json!({
            "base_revision": revision,
            "actions": [{"action": "split", "track": 0, "at": 1.0}]
        })),
    );
    assert_eq!(refused["error"]["code"], -32602, "{refused}");
    assert_eq!(refused["error"]["data"]["kind"], "annotation_invalid");
    let show = call(&mut serve, 4, "project.show", None);
    assert_eq!(show["result"]["revision"], revision);
    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn a_transition_reports_its_created_id() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");
    let applied = call(
        &mut serve,
        2,
        "action.apply",
        Some(json!({
            "base_revision": revision,
            "actions": [{
                "action": "transition",
                "track": 0,
                "at": 2.0,
                "kind": "Dissolve",
                "len": {"frames": 12}
            }]
        })),
    );
    let created = applied["result"]["created"].as_array().expect("created");
    assert_eq!(created.len(), 1, "{applied}");
    let show = call_past_events(&mut serve, 3, "project.show", None);
    let found = active(&show["result"])["timeline"]["tracks"][0]["segments"]
        .as_array()
        .expect("segments")
        .iter()
        .filter_map(|segment| segment.get("Transition"))
        .any(|transition| transition["id"] == created[0]);
    assert!(
        found,
        "the created transition id names the blend: {applied}"
    );
    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn intent_apply_reports_the_same_shape() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");
    let proposed = call(
        &mut serve,
        2,
        "intent.propose",
        Some(json!({
            "expert": "clip",
            "expert_version": "0.1",
            "sequence": 1,
            "title": "split",
            "brief": "shape",
            "actions": [{"action": "split", "track": 0, "at": 1.0}],
            "base_revision": revision
        })),
    );
    let id = proposed["result"]["id"].as_u64().expect("intent id");
    let _ = call(
        &mut serve,
        3,
        "intent.approve",
        Some(json!({"id": id, "by": "Human"})),
    );
    let applied = call(
        &mut serve,
        4,
        "intent.apply",
        Some(json!({"id": id, "base_revision": revision})),
    );
    let outcome = &applied["result"];
    assert!(outcome["diff"].is_object(), "{applied}");
    assert!(
        outcome["created"]
            .as_array()
            .is_some_and(|ids| !ids.is_empty()),
        "an intent apply names its created clip: {applied}"
    );
    assert!(outcome["anchor"].is_string(), "{applied}");
    assert!(serve.finish().success(), "serve exits cleanly");
}
