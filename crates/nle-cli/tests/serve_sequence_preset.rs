//! The preset pin/inherit wire choices through a real serve session.

mod common;

use common::Sandbox;
use common::rpc::call;
use serde_json::json;

#[test]
fn sequence_preset_round_trips_through_the_server() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();

    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");

    // Add with an explicit tier; the summary carries it.
    let added = call(
        &mut serve,
        2,
        "sequence.add",
        Some(json!({
            "base_revision": revision,
            "name": "Master",
            "preset": "max"
        })),
    );
    let after_add = added["result"]["revision"].as_u64().expect("revision");
    assert_eq!(added["result"]["sequence"]["preset"], "max");
    let _ = serve.read(); // project.changed
    let _ = serve.read(); // sequence.changed

    // Set a non-active sequence's tier by id: #2 was added with max, the
    // active sequence (#1) must stay max while #2 becomes preview.
    let set = call(
        &mut serve,
        3,
        "sequence.preset",
        Some(json!({"base_revision": after_add, "id": 2, "preset": "preview"})),
    );
    let after_set = set["result"]["revision"].as_u64().expect("revision");
    assert_eq!(after_set, after_add + 1);
    assert_eq!(set["result"]["active"], 1, "the setter does not switch");
    assert_eq!(set["result"]["sequence"]["id"], 2);
    assert_eq!(set["result"]["sequence"]["preset"], "preview");
    let event = serve.read();
    assert_eq!(event["method"], "project.changed");
    let event = serve.read();
    assert_eq!(event["method"], "sequence.changed");

    // The persisted project and the listing agree; #1 kept the default tier
    // and only non-active #2 moved to preview.
    let show = call(&mut serve, 4, "project.show", None);
    assert_eq!(
        show["result"]["sequences"][0]["export_preset"], "balanced",
        "#1 was not the target and kept its tier"
    );
    assert_eq!(show["result"]["sequences"][1]["export_preset"], "preview");
    let list = call(&mut serve, 5, "sequence.list", None);
    assert_eq!(list["result"]["sequences"][0]["preset"], "balanced");
    assert_eq!(list["result"]["sequences"][1]["preset"], "preview");

    // Derive copies the source (#2) tier unless the call overrides it.
    let copy = call(
        &mut serve,
        6,
        "sequence.derive",
        Some(json!({"base_revision": after_set, "from": 2, "name": "Copy"})),
    );
    assert_eq!(copy["result"]["sequence"]["preset"], "preview");
    let _ = serve.read();
    let _ = serve.read();
    let overridden = call(
        &mut serve,
        7,
        "sequence.derive",
        Some(json!({
            "base_revision": after_set + 1,
            "from": 2,
            "name": "Override",
            "preset": "max"
        })),
    );
    assert_eq!(overridden["result"]["sequence"]["preset"], "max");
    let _ = serve.read();
    let _ = serve.read();

    // The pin and inherit choices are explicit wire writes: inherit drops the
    // spec key (the revision moves even when the live tier happens to match),
    // and regenerate can re-pin or clear it in the same write.
    let inherited = call(
        &mut serve,
        8,
        "sequence.preset",
        Some(json!({
            "base_revision": after_set + 2,
            "id": 4,
            "inherit": true
        })),
    );
    let after_inherit = inherited["result"]["revision"].as_u64().expect("revision");
    assert_eq!(after_inherit, after_set + 3);
    assert_eq!(inherited["result"]["sequence"]["preset"], "preview");
    let _ = serve.read(); // project.changed
    let _ = serve.read(); // sequence.changed
    let show = call(&mut serve, 9, "project.show", None);
    assert_eq!(
        show["result"]["sequences"][3]["origin"]["Derived"]["spec"],
        json!({"kind": "copy"}),
        "the inherit cleared the spec key"
    );

    let repinned = call(
        &mut serve,
        10,
        "sequence.regenerate",
        Some(json!({
            "base_revision": after_inherit,
            "id": 4,
            "force": true,
            "preset": "max"
        })),
    );
    let after_pin = repinned["result"]["revision"].as_u64().expect("revision");
    assert_eq!(after_pin, after_inherit + 1);
    assert_eq!(repinned["result"]["sequence"]["preset"], "max");
    let _ = serve.read(); // project.changed
    let _ = serve.read(); // sequence.changed
    let show = call(&mut serve, 11, "project.show", None);
    assert_eq!(
        show["result"]["sequences"][3]["origin"]["Derived"]["spec"],
        json!({"kind": "copy", "preset": "max"})
    );

    let cleared = call(
        &mut serve,
        12,
        "sequence.regenerate",
        Some(json!({
            "base_revision": after_pin,
            "id": 4,
            "force": true,
            "inherit": true
        })),
    );
    let after_clear = cleared["result"]["revision"].as_u64().expect("revision");
    assert_eq!(after_clear, after_pin + 1);
    assert_eq!(cleared["result"]["sequence"]["preset"], "preview");
    let _ = serve.read(); // project.changed
    let _ = serve.read(); // sequence.changed
    let show = call(&mut serve, 13, "project.show", None);
    assert_eq!(
        show["result"]["sequences"][3]["origin"]["Derived"]["spec"],
        json!({"kind": "copy"}),
        "the regenerate cleared the spec key"
    );

    let both = call(
        &mut serve,
        14,
        "sequence.regenerate",
        Some(json!({
            "base_revision": after_clear,
            "id": 4,
            "preset": "max",
            "inherit": true
        })),
    );
    assert_eq!(both["error"]["code"], -32602, "{both}");
    let neither = call(
        &mut serve,
        15,
        "sequence.preset",
        Some(json!({"base_revision": after_clear, "id": 4})),
    );
    assert_eq!(neither["error"]["code"], -32602, "{neither}");

    // Unknown ids and a stale CAS are errors, not writes.
    let unknown = call(
        &mut serve,
        16,
        "sequence.preset",
        Some(json!({"base_revision": after_clear, "id": 99, "preset": "max"})),
    );
    assert_eq!(unknown["error"]["code"], -32602, "{unknown}");
    let stale = call(
        &mut serve,
        17,
        "sequence.preset",
        Some(json!({"base_revision": revision, "id": 1, "preset": "max"})),
    );
    assert_eq!(stale["error"]["code"], -32001);

    assert!(serve.finish().success(), "serve exits cleanly");
}
