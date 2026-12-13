//! Behaviour: `nile intent` read commands must not write project state.
//!
//! Listing/showing an intent is a read. Loading the session for it must not
//! copy legacy sidecars into `.nile/<project>/`, which a later write would
//! then treat as the current state.

mod common;

use common::*;

#[test]
fn intent_read_does_not_migrate_legacy_sidecars() {
    let s = Sandbox::new();
    s.base();
    std::fs::write(s.file("p.history.json"), r#"{"version":29,"stacks":{}}"#)
        .expect("seed legacy history");
    std::fs::write(s.file("p.clipboard.json"), r#"{"version":1,"entries":[]}"#)
        .expect("seed legacy clipboard");

    let out = s.ok(&["intent", "ls"]);
    assert!(out.contains("no intents"), "{out}");
    let state = s.state_dir();
    assert!(
        !state.join("history.json").exists(),
        "a read migrated the legacy history"
    );
    assert!(
        !state.join("clipboard.json").exists(),
        "a read migrated the legacy clipboard"
    );
}

use serde_json::{Value, json};

/// Send one request and read until its reply, draining the events the
/// previous apply queued (the server writes the response first).
fn call_events(serve: &mut common::Serve, id: u64, method: &str, params: Option<Value>) -> Value {
    let mut request = json!({"jsonrpc": "2.0", "id": id, "method": method});
    if let Some(params) = params {
        request["params"] = params;
    }
    serve.send(&request);
    loop {
        let line = serve.read();
        if line["id"].as_u64() == Some(id) {
            return line;
        }
        assert!(line["method"].is_string(), "unexpected line {line}");
    }
}

fn revision(serve: &mut common::Serve) -> u64 {
    call_events(serve, 1, "hello", None)["result"]["revision"]
        .as_u64()
        .expect("revision")
}

/// One approved split proposal against `base`.
fn propose(serve: &mut common::Serve, id: u64, base: u64, at: f64) -> u64 {
    let reply = call_events(
        serve,
        id,
        "intent.propose",
        Some(json!({
            "expert": "clip",
            "expert_version": "0.1",
            "sequence": 1,
            "title": format!("split at {at}"),
            "actions": [{"action": "split", "track": 0, "at": at}],
            "base_revision": base,
        })),
    );
    assert_eq!(reply["result"]["state"], "proposed", "{reply}");
    reply["result"]["id"].as_u64().expect("intent id")
}

fn approve(serve: &mut common::Serve, id: u64, n: u64) {
    let reply = call_events(
        serve,
        n,
        "intent.approve",
        Some(json!({"id": id, "by": "Human"})),
    );
    assert_eq!(reply["result"]["state"], "approved", "{reply}");
}

/// A batch assembles approved intents one at a time. Delivering the first
/// bumps the revision, so the second (built on the same base) is stale: the
/// server names that intent in the typed conflict, the batch driver
/// re-proposes it, the human re-approves, and the next assemble lands it.
#[test]
fn a_stale_batch_intent_is_named_and_reproposed() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let base = revision(&mut serve);

    // Both intents are proposed and approved against the same base — the
    // batch state a driver collects before assembling anything.
    let first = propose(&mut serve, 2, base, 1.0);
    let second = propose(&mut serve, 3, base, 3.0);
    approve(&mut serve, first, 4);
    approve(&mut serve, second, 5);

    // Deliver the first: the project moves past both bases.
    let delivered = call_events(
        &mut serve,
        6,
        "intent.apply",
        Some(json!({"id": first, "base_revision": base})),
    );
    assert_eq!(delivered["result"]["intent"]["state"], "applied");
    let after = delivered["result"]["revision"]
        .as_u64()
        .expect("revision after deliver");
    assert!(after > base);

    // The request token is current, but the intent's own base is stale. The
    // refusal is typed and carries the id the batch must re-propose.
    let stale = call_events(
        &mut serve,
        7,
        "intent.apply",
        Some(json!({"id": second, "base_revision": after})),
    );
    assert_eq!(stale["error"]["code"], -32001, "{stale}");
    assert_eq!(stale["error"]["data"]["intent"], second, "{stale}");
    assert_eq!(stale["error"]["data"]["expected"], base, "{stale}");
    assert_eq!(stale["error"]["data"]["actual"], after, "{stale}");
    assert!(
        stale["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains(&second.to_string())),
        "{stale}"
    );

    // Re-propose against the live revision, re-approve, assemble again.
    let retry = propose(&mut serve, 8, after, 3.0);
    approve(&mut serve, retry, 9);
    let assembled = call_events(
        &mut serve,
        10,
        "intent.apply",
        Some(json!({"id": retry, "base_revision": after})),
    );
    assert_eq!(
        assembled["result"]["intent"]["state"], "applied",
        "{assembled}"
    );
    assert!(
        assembled["result"]["revision"].as_u64().unwrap() > after,
        "{assembled}"
    );
}
