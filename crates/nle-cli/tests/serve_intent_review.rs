//! `intent.annotate`: human reviewer notes on the intent store, never the
//! project.

use nle_store::prelude::*;
mod common;

use common::rpc::call;
use common::{P, Sandbox};
use nle_core::{Actor, Intent, Project};
use nle_store::IntentStore;
use serde_json::json;

fn hello_revision(serve: &mut common::Serve) -> u64 {
    call(serve, 1, "hello", None)["result"]["revision"]
        .as_u64()
        .expect("revision")
}

#[test]
fn intent_annotate_is_human_only_store_state() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let project = Project::load(&sandbox.file(P)).expect("project");
    let mut intent = Intent::proposed(
        "clip".into(),
        "0.1".into(),
        Actor::Agent("clip/0.1".into()),
        1,
        "Needs a note".into(),
        project.revision,
    );
    intent.brief = "keep the opener".into();
    let store = IntentStore::at(&sandbox.file(P));
    let id = store.create(intent).expect("intent").id;
    let mut serve = sandbox.serve();
    let revision = hello_revision(&mut serve);

    let annotated = call(
        &mut serve,
        2,
        "intent.annotate",
        Some(json!({"id": id, "by": "Human", "note": "  tighten the opening  "})),
    );
    assert_eq!(
        annotated["result"]["review_note"], "tighten the opening",
        "{annotated}"
    );
    assert_eq!(annotated["result"]["state"], "proposed");
    assert_eq!(hello_revision(&mut serve), revision, "store-only");
    let shown = call(&mut serve, 3, "intent.get", Some(json!({"id": id})));
    assert_eq!(shown["result"]["review_note"], "tighten the opening");

    let agent = call(
        &mut serve,
        4,
        "intent.annotate",
        Some(json!({
            "id": id,
            "by": {"Agent": "clip/0.1"},
            "note": "trust me"
        })),
    );
    assert_eq!(agent["error"]["code"], -32602, "{agent}");
    assert_eq!(
        store.get(id).expect("stored").review_note,
        "tighten the opening"
    );

    let cleared = call(
        &mut serve,
        5,
        "intent.annotate",
        Some(json!({"id": id, "by": "Human", "note": "   "})),
    );
    assert!(cleared["result"].get("review_note").is_none(), "{cleared}");
    assert_eq!(store.get(id).expect("stored").review_note, "");
}
