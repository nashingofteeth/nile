//! Golden wire catalog: every `Call`'s method + params and the matching
//! `Reply` payload, serialized exactly as the protocol sends them.
//!
//! `all_calls()` is the exhaustive sample list the fake handler already
//! answers; re-encoding each reply through `Reply::encode` checks the typed
//! pairing too. `scripts/parity.sh capture` rewrites the snapshot, ordinary
//! `cargo test` compares it.

mod common;

use std::collections::BTreeSet;
use std::path::Path;

use common::{Fake, all_calls};
use nle_protocol::{Call, Handler, Hello};
use serde_json::{Value, json};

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

fn snapshot() -> String {
    let mut rows = Vec::new();
    for call in all_calls() {
        let method = call.method().to_string();
        let mut params = with_base(call.params().expect("params"), 7);
        normalize(&mut params);
        let call = Call::decode(&method, params.clone()).expect("decoded sample");
        let reply = Fake::new(7).handle(&call).expect("reply");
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

    serde_json::to_string_pretty(&json!({"calls": rows})).expect("pretty JSON") + "\n"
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

#[test]
fn the_wire_catalog_matches_the_snapshot() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/parity/wire.json");
    let actual = snapshot();
    if std::env::var_os("UPDATE_PARITY").is_some() {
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
    assert_eq!(
        actual,
        expected,
        "the wire catalog drifted from {}; run scripts/parity.sh capture and review the diff",
        path.display()
    );
}
