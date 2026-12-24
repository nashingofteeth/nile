//! Golden wire catalog: every `Call`'s method + params and the matching
//! `Reply` payload, serialized exactly as the protocol sends them, plus one
//! JSON row per `Action` variant (field names and units).
//!
//! `all_calls()` is the exhaustive sample list the fake handler already
//! answers; re-encoding each reply through `Reply::encode` checks the typed
//! pairing too. The method set and the reply-kind set are both asserted, so a
//! new catalog method or reply variant cannot sit outside the snapshot.
//!
//! `scripts/parity.sh capture` rewrites the goldens (both env markers are
//! required); ordinary `cargo test` compares.

mod common;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use common::{Fake, all_calls};
use nle_protocol::{Call, Handler, Hello};
use serde_json::{Value, json};

fn capturing() -> bool {
    std::env::var_os("UPDATE_PARITY").is_some() && std::env::var_os("PARITY_CAPTURE").is_some()
}

fn parity_file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/parity")
        .join(name)
}

fn first_diff(actual: &str, expected: &str) -> String {
    for (i, (a, b)) in actual.lines().zip(expected.lines()).enumerate() {
        if a != b {
            return format!("line {}:\n  actual:   {a}\n  expected: {b}", i + 1);
        }
    }
    format!(
        "line {}: one side ended early",
        actual.lines().count().max(expected.lines().count())
    )
}

fn compare_or_capture(name: &str, actual: String) {
    let path = parity_file(name);
    if capturing() {
        std::fs::create_dir_all(path.parent().expect("snapshot parent")).expect("snapshot dir");
        std::fs::write(&path, actual).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
        return;
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "read {}: {e}; run scripts/parity.sh capture",
            path.display()
        )
    });
    if actual != expected {
        panic!(
            "the wire catalog drifted from {} at {}\nrun scripts/parity.sh capture and review the diff",
            path.display(),
            first_diff(&actual, &expected)
        );
    }
}

/// The sample calls use several base revisions; the fake handler starts at
/// one revision, so normalize the CAS field before decoding. The snapshot
/// pins the schema, not the sample's revision number.
fn with_base(mut params: Value, base: u64) -> Value {
    if let Some(object) = params.as_object_mut()
        && object.contains_key("base_revision")
    {
        object.insert("base_revision".to_string(), json!(base));
    }
    params
}

/// The fake handler stamps intents with the wall clock. The snapshot pins the
/// schema, not the capture time, so a numeric `created`/`updated`/`at` becomes
/// zero; a rational `at` (`"3/2"`) is left alone.
fn normalize(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, child) in map.iter_mut() {
                if matches!(key.as_str(), "created" | "updated" | "at") && child.is_number() {
                    *child = json!(0);
                } else {
                    normalize(child);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(normalize),
        _ => {}
    }
}

/// Keep in sync with `Reply::kind` (its exhaustive match fails first when a
/// variant is added); the set equality below then catches a variant that no
/// sample produces.
fn expected_reply_kinds() -> BTreeSet<&'static str> {
    [
        "project",
        "hello",
        "edl",
        "outcome",
        "sequences",
        "sequence",
        "media",
        "annotations",
        "checks",
        "analysis",
        "analysis list",
        "analysis record",
        "preview",
        "playhead",
        "job",
        "jobs",
        "pruned",
        "history",
        "intents",
        "intent",
        "intent apply",
        "transcribe",
        "look sheet",
        "transcript slice",
        "level slice",
        "expectation catalog",
        "expectation check",
    ]
    .into_iter()
    .collect()
}

fn wire_snapshot() -> String {
    let mut rows = Vec::new();
    let mut kinds = BTreeSet::new();
    for call in all_calls() {
        let method = call.method().to_string();
        let mut params = with_base(call.params().expect("params"), 7);
        normalize(&mut params);
        let call = Call::decode(&method, params.clone()).expect("decoded sample");
        let reply = Fake::new(7).handle(&call).expect("reply");
        kinds.insert(reply.kind());
        let mut result = reply.encode(&call).expect("reply encodes for its call");
        normalize(&mut result);
        rows.push(json!({"method": method, "params": params, "result": result}));
    }
    rows.sort_by(|a, b| a["method"].as_str().cmp(&b["method"].as_str()));

    // The fake answers every `Call`; this guard catches a newly added method
    // that `all_calls` forgot to sample, so the snapshot cannot silently
    // cover less than the catalog.
    let served: BTreeSet<String> = Hello::new(0, 0, 1).methods.into_iter().collect();
    let sampled: BTreeSet<String> = rows
        .iter()
        .map(|row| row["method"].as_str().expect("method").to_string())
        .collect();
    assert_eq!(
        sampled, served,
        "all_calls must sample every protocol method"
    );
    assert_eq!(
        kinds,
        expected_reply_kinds(),
        "all_calls must sample every Reply kind"
    );

    serde_json::to_string_pretty(&json!({"calls": rows})).expect("pretty JSON") + "\n"
}

fn action_snapshot() -> String {
    let actions: Vec<Value> = nle_core::action::sample_actions()
        .iter()
        .map(|action| serde_json::to_value(action).expect("action serializes"))
        .collect();
    serde_json::to_string_pretty(&json!({"actions": actions})).expect("pretty JSON") + "\n"
}

#[test]
fn the_wire_catalog_matches_the_snapshot() {
    compare_or_capture("wire.json", wire_snapshot());
}

#[test]
fn the_action_wire_matches_the_snapshot() {
    compare_or_capture("actions.json", action_snapshot());
}
