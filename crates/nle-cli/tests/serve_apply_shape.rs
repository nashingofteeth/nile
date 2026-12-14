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
fn an_explicit_paste_refuses_a_self_assigned_clip_id() {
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

    let mut hardcoded = clip.clone();
    hardcoded["id"] = json!(7);
    let refused = call(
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
                "segment": {"Clip": hardcoded}
            }]
        })),
    );
    assert_eq!(refused["error"]["code"], -32602, "{refused}");
    assert_eq!(refused["error"]["data"]["kind"], "paste_explicit_id");

    let mut assigned = clip;
    assigned["id"] = json!(0);
    let applied = call(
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
