//! `intent.preview` wire evidence: the preview playhead is converted at the
//! planned post-edit sequence's frame rate, not the live pre-plan one.

mod common;

use common::Sandbox;
use common::rpc::call;
use serde_json::json;

fn hello_revision(serve: &mut common::Serve) -> u64 {
    call(serve, 1, "hello", None)["result"]["revision"]
        .as_u64()
        .expect("revision")
}

#[test]
fn intent_preview_server_playhead_uses_the_planned_sequence_fps() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let revision = hello_revision(&mut serve);
    let proposed = call(
        &mut serve,
        2,
        "intent.propose",
        Some(json!({
            "expert": "clip",
            "expert_version": "0.1",
            "sequence": 1,
            "title": "Preview at 24 fps",
            "sequence_plan": {
                "kind": "derive",
                "from": 1,
                "name": "24 fps copy",
                "fps": "24/1"
            },
            "actions": [{
                "action": "delete_range",
                "track": 0,
                "start": 1,
                "end": 1,
                "ripple": true
            }],
            "base_revision": revision
        })),
    );
    let id = proposed["result"]["id"].as_u64().expect("intent id");
    let preview = call(&mut serve, 3, "intent.preview", Some(json!({"id": id})));
    assert_eq!(preview["result"]["playhead"], "2/1", "{preview}");
    assert_eq!(
        preview["result"]["evidence"]["diff"]["playhead"]["explicit"], "2/1",
        "{preview}"
    );
    assert_eq!(
        preview["result"]["evidence"]["diff"]["playhead"]["after"], "2/1",
        "{preview}"
    );
    assert_eq!(
        preview["result"]["evidence"]["diff"]["playhead"]["sequence_after"], 2,
        "{preview}"
    );
    let show = call(&mut serve, 4, "project.show", None);
    assert_eq!(show["result"]["revision"], revision, "preview did not save");
    assert_eq!(show["result"]["sequences"].as_array().unwrap().len(), 1);
}
