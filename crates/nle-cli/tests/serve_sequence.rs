//! `nile serve` sequence and media methods: add/derive/use/audio, media
//! pooling, per-sequence usage and the undo scoping that follows them.

mod common;

use common::rpc::{active, call};
use common::{P, Sandbox};
use serde_json::json;

#[test]
fn sequence_list_use_and_add_round_trip() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();

    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");

    let list = call(&mut serve, 2, "sequence.list", None);
    assert_eq!(list["result"]["revision"], revision);
    assert_eq!(list["result"]["active"], 1);
    assert_eq!(list["result"]["sequences"].as_array().unwrap().len(), 1);
    assert_eq!(list["result"]["sequences"][0]["name"], "Sequence 1");
    assert_eq!(list["result"]["sequences"][0]["clips"], 3);

    // Add: a model write, so CAS and a revision bump.
    let added = call(
        &mut serve,
        3,
        "sequence.add",
        Some(json!({
            "base_revision": revision,
            "name": "Vertical",
            "fps": "30/1",
            "video": {"width": 1080, "height": 1920}
        })),
    );
    let after_add = added["result"]["revision"].as_u64().expect("revision");
    assert_eq!(after_add, revision + 1);
    assert_eq!(added["result"]["active"], 1, "add does not switch");
    assert_eq!(added["result"]["sequence"]["id"], 2);
    assert_eq!(added["result"]["sequence"]["name"], "Vertical");
    assert_eq!(added["result"]["sequence"]["clips"], 0);
    assert_eq!(added["result"]["sequence"]["video"]["width"], 1080);
    assert_eq!(
        added["result"]["sequence"]["preset"], "balanced",
        "an omitted preset is the model default"
    );
    assert_eq!(serve.read()["method"], "project.changed");
    let event = serve.read();
    assert_eq!(event["method"], "sequence.changed");
    assert_eq!(event["params"]["active"], 1);

    // Use: session state, so the revision does not move.
    let used = call(&mut serve, 4, "sequence.use", Some(json!({"id": 2})));
    assert_eq!(used["result"]["revision"], after_add);
    assert_eq!(used["result"]["active"], 2);
    assert_eq!(used["result"]["sequence"]["id"], 2);
    let event = serve.read();
    assert_eq!(event["method"], "sequence.changed");
    assert_eq!(event["params"]["active"], 2);
    assert_eq!(event["params"]["revision"], after_add);

    let list = call(&mut serve, 5, "sequence.list", None);
    assert_eq!(list["result"]["active"], 2);
    assert_eq!(list["result"]["sequences"].as_array().unwrap().len(), 2);

    // Refusals keep serving.
    let bad_id = call(&mut serve, 6, "sequence.use", Some(json!({"id": 99})));
    assert_eq!(bad_id["error"]["code"], -32602);
    let bad_fps = call(
        &mut serve,
        7,
        "sequence.add",
        Some(json!({
            "base_revision": after_add,
            "name": "Zero",
            "fps": "0/1"
        })),
    );
    assert_eq!(bad_fps["error"]["code"], -32602);
    let stale = call(
        &mut serve,
        8,
        "sequence.add",
        Some(json!({"base_revision": revision, "name": "Stale"})),
    );
    assert_eq!(stale["error"]["code"], -32001);

    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn sequence_derive_round_trips_through_the_server() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();

    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");
    let derived = call(
        &mut serve,
        2,
        "sequence.derive",
        Some(json!({
            "base_revision": revision,
            "from": 1,
            "name": "Vertical copy",
            "fps": "24/1",
            "video": {"width": 1080, "height": 1920}
        })),
    );
    assert_eq!(derived["result"]["revision"], revision + 1);
    assert_eq!(derived["result"]["active"], 1, "derive does not switch");
    assert_eq!(derived["result"]["sequence"]["id"], 2);
    assert_eq!(derived["result"]["sequence"]["name"], "Vertical copy");
    assert_eq!(
        derived["result"]["sequence"]["clips"], 3,
        "the copied timeline has the source clips"
    );
    assert_eq!(derived["result"]["sequence"]["fps"], "24/1");
    assert_eq!(derived["result"]["sequence"]["video"]["width"], 1080);
    // Provenance and the edit counter ride on the summary, so a remote client
    // can show "from #1" and "N manual edit(s)" like the local CLI.
    assert_eq!(
        derived["result"]["sequence"]["origin"],
        json!({"kind": "derived", "from": 1})
    );
    assert_eq!(derived["result"]["sequence"]["manual_edits"], 0);
    assert_eq!(serve.read()["method"], "project.changed");
    let event = serve.read();
    assert_eq!(event["method"], "sequence.changed");
    assert_eq!(event["params"]["active"], 1);

    let list = call(&mut serve, 3, "sequence.list", None);
    assert_eq!(list["result"]["sequences"].as_array().unwrap().len(), 2);
    assert_eq!(list["result"]["sequences"][1]["id"], 2);
    assert_eq!(
        list["result"]["sequences"][0]["origin"],
        json!({"kind": "root"}),
        "the source is a root sequence"
    );

    let bad = call(
        &mut serve,
        4,
        "sequence.derive",
        Some(json!({
            "base_revision": revision + 1,
            "from": 99,
            "name": "Missing"
        })),
    );
    assert_eq!(bad["error"]["code"], -32602);
    let zero = call(
        &mut serve,
        5,
        "sequence.derive",
        Some(json!({
            "base_revision": revision + 1,
            "from": 1,
            "name": "Zero canvas",
            "video": {"width": 0, "height": 720}
        })),
    );
    assert_eq!(zero["error"]["code"], -32602, "{zero}");
    let stale = call(
        &mut serve,
        6,
        "sequence.derive",
        Some(json!({
            "base_revision": revision,
            "from": 1,
            "name": "Stale"
        })),
    );
    assert_eq!(stale["error"]["code"], -32001);

    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn sequence_regenerate_round_trips_and_gates_manual_edits() {
    let sandbox = Sandbox::new();
    sandbox.base();
    sandbox.ok(&[
        "sequence", "derive", "--from", "1", "--name", "Copy", "--size", "320x240", "--fps",
        "24/1", "--preset", "preview",
    ]);
    // Change the source, then give the copy a manual edit of its own.
    sandbox.ok(&["split", "--at", "1"]);
    sandbox.ok(&["sequence", "use", "2"]);
    sandbox.ok(&["split", "--at", "3"]);
    sandbox.ok(&["seek", "5"]);
    // Shrink the source after the snapshot: the copy's preserved 5 s playhead
    // no longer fits the 4 s timeline it is about to inherit, so the refresh
    // clamps it and reports a playhead event.
    sandbox.ok(&["sequence", "use", "1"]);
    sandbox.ok(&["delete", "--clip", "3", "--ripple"]);
    sandbox.ok(&["sequence", "use", "2"]);
    let mut serve = sandbox.serve();

    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");

    // The manual-edit gate refuses without force and does not mutate.
    let refused = call(
        &mut serve,
        2,
        "sequence.regenerate",
        Some(json!({"base_revision": revision, "id": 2})),
    );
    assert_eq!(refused["error"]["code"], -32602, "{refused}");
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("manual edit"),
        "{refused}"
    );
    let listed = call(&mut serve, 3, "sequence.list", None);
    assert_eq!(
        listed["result"]["sequences"][1]["origin"],
        json!({"kind": "derived", "from": 1}),
        "the list names the copy's source"
    );
    assert_eq!(
        listed["result"]["sequences"][1]["manual_edits"], 1,
        "the copy's own split is one manual edit"
    );
    let unchanged = call(&mut serve, 4, "hello", None);
    assert_eq!(
        unchanged["result"]["revision"], revision,
        "a refused regeneration is not a model write"
    );

    let forced = call(
        &mut serve,
        5,
        "sequence.regenerate",
        Some(json!({"base_revision": revision, "id": 2, "force": true})),
    );
    assert_eq!(forced["result"]["revision"], revision + 1);
    assert_eq!(
        forced["result"]["active"], 2,
        "regeneration does not switch"
    );
    assert_eq!(forced["result"]["sequence"]["id"], 2);
    assert_eq!(forced["result"]["sequence"]["fps"], "24/1");
    assert_eq!(forced["result"]["sequence"]["video"]["width"], 320);
    assert_eq!(forced["result"]["sequence"]["preset"], "preview");
    assert_eq!(
        forced["result"]["sequence"]["playhead"], "95/24",
        "4 s at 24 fps clamps the preserved 5 s cursor to its last frame"
    );
    assert_eq!(
        forced["result"]["sequence"]["origin"],
        json!({"kind": "derived", "from": 1}),
        "regeneration keeps the source it was derived from"
    );
    assert_eq!(
        forced["result"]["sequence"]["manual_edits"], 0,
        "force reset the counter on the summary too"
    );
    assert_eq!(serve.read()["method"], "project.changed");
    let event = serve.read();
    assert_eq!(event["method"], "sequence.changed");
    assert_eq!(event["params"]["active"], 2);
    let event = serve.read();
    assert_eq!(event["method"], "playhead");
    assert_eq!(event["params"]["at"], "95/24");

    let show = call(&mut serve, 6, "project.show", None);
    let copy = &show["result"]["sequences"][1];
    assert_eq!(copy["manual_edits"], 0, "force reset the counter");
    assert_eq!(
        copy["timeline"], show["result"]["sequences"][0]["timeline"],
        "the copy took the changed source timeline"
    );

    let stale = call(
        &mut serve,
        7,
        "sequence.regenerate",
        Some(json!({"base_revision": revision, "id": 2, "force": true})),
    );
    assert_eq!(stale["error"]["code"], -32001);

    assert!(serve.finish().success(), "serve exits cleanly");
}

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

#[test]
fn sequence_audio_round_trips_through_the_server() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();

    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");

    // A model write: CAS, revision bump, both sequence events.
    let set = call(
        &mut serve,
        2,
        "sequence.audio",
        Some(json!({
            "base_revision": revision,
            "audio": {
                "normalize": true,
                "fade_in": "1/2",
                "fade_out": "1/1"
            }
        })),
    );
    let after = set["result"]["revision"].as_u64().expect("revision");
    assert_eq!(after, revision + 1);
    assert_eq!(set["result"]["active"], 1);
    assert_eq!(set["result"]["sequence"]["id"], 1);
    assert_eq!(set["result"]["sequence"]["audio"]["normalize"], true);
    assert_eq!(set["result"]["sequence"]["audio"]["fade_in"], "1/2");
    assert_eq!(set["result"]["sequence"]["audio"]["fade_out"], "1/1");
    let event = serve.read();
    assert_eq!(event["method"], "project.changed");
    assert_eq!(event["params"]["revision"], after);
    let event = serve.read();
    assert_eq!(event["method"], "sequence.changed");
    assert_eq!(event["params"]["active"], 1);
    assert_eq!(event["params"]["revision"], after);

    // The persisted project and the sequence listing agree.
    let show = call(&mut serve, 3, "project.show", None);
    assert_eq!(
        active(&show["result"])["audio"]["normalize"],
        true,
        "project.show carries the field"
    );
    let list = call(&mut serve, 4, "sequence.list", None);
    assert_eq!(list["result"]["sequences"][0]["audio"]["normalize"], true);
    assert_eq!(list["result"]["sequences"][0]["audio"]["fade_in"], "1/2");

    // A stale CAS is an error, not a write.
    let stale = call(
        &mut serve,
        5,
        "sequence.audio",
        Some(json!({
            "base_revision": revision,
            "audio": {"normalize": false, "fade_in": "0/1", "fade_out": "0/1"}
        })),
    );
    assert_eq!(stale["error"]["code"], -32001);

    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn sequence_use_reports_the_adopted_playhead() {
    let sandbox = Sandbox::new();
    sandbox.base();
    sandbox.ok(&["sequence", "add", "Second"]);
    sandbox.ok(&["sequence", "use", "2"]);
    sandbox.ok(&["add", "red.mp4", "--in", "0", "--out", "2"]);
    sandbox.ok(&["seek", "1.5"]);
    sandbox.ok(&["sequence", "use", "1"]);
    let mut serve = sandbox.serve();

    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");
    call(&mut serve, 2, "sequence.use", Some(json!({"id": 2})));
    let event = serve.read();
    assert_eq!(event["method"], "sequence.changed");
    assert_eq!(event["params"]["revision"], revision);
    let event = serve.read();
    assert_eq!(event["method"], "playhead");
    assert_eq!(event["params"]["at"], "3/2");

    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn a_failed_sequence_use_does_not_change_the_reported_active_sequence() {
    let sandbox = Sandbox::new();
    sandbox.base();
    sandbox.ok(&["sequence", "add", "Second"]);
    let mut serve = sandbox.serve();

    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");

    // Make the project path unwritable: the switch cannot be persisted.
    let path = sandbox.file(P);
    std::fs::remove_file(&path).expect("remove the project");
    std::fs::create_dir(&path).expect("replace it with a directory");

    let failed = call(&mut serve, 2, "sequence.use", Some(json!({"id": 2})));
    assert_eq!(failed["error"]["code"], -32603, "{failed}");

    let list = call(&mut serve, 3, "sequence.list", None);
    assert_eq!(
        list["result"]["active"], 1,
        "the failed switch was rolled back"
    );
    assert_eq!(list["result"]["revision"], revision);
    assert_eq!(list["result"]["sequences"].as_array().unwrap().len(), 2);

    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn protocol_undo_is_scoped_to_the_active_sequence() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();

    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");

    let split = call(
        &mut serve,
        2,
        "action.apply",
        Some(json!({
            "base_revision": revision,
            "actions": [{"action": "split", "track": 0, "at": 1.0}]
        })),
    );
    let after_split = split["result"]["revision"].as_u64().expect("revision");
    let _ = serve.read(); // project.changed

    let added = call(
        &mut serve,
        3,
        "sequence.add",
        Some(json!({"base_revision": after_split, "name": "Second"})),
    );
    let after_add = added["result"]["revision"].as_u64().expect("revision");
    let _ = serve.read(); // project.changed
    let _ = serve.read(); // sequence.changed

    call(&mut serve, 4, "sequence.use", Some(json!({"id": 2})));
    let _ = serve.read(); // sequence.changed

    let refused = call(
        &mut serve,
        5,
        "undo",
        Some(json!({"base_revision": after_add})),
    );
    assert_eq!(refused["error"]["code"], -32600, "nothing to undo on 2");

    call(&mut serve, 6, "sequence.use", Some(json!({"id": 1})));
    let _ = serve.read(); // sequence.changed
    let undone = call(
        &mut serve,
        7,
        "undo",
        Some(json!({"base_revision": after_add})),
    );
    assert_eq!(undone["result"]["changed"], true);
    let _ = serve.read(); // project.changed
    let _ = serve.read(); // playhead

    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn media_list_and_add_round_trip() {
    let sandbox = Sandbox::new();
    sandbox.base();
    std::fs::copy(sandbox.file("red.mp4"), sandbox.file("extra.mp4")).expect("copy media");
    let mut serve = sandbox.serve();

    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");

    let list = call(&mut serve, 2, "media.list", None);
    assert_eq!(list["result"]["revision"], revision);
    assert_eq!(list["result"]["assets"].as_array().unwrap().len(), 3);
    assert_eq!(
        list["result"]["assets"][0]["used_by"],
        json!([{"sequence": 1, "segment": 1}])
    );

    let added = call(
        &mut serve,
        3,
        "media.add",
        Some(json!({
            "base_revision": revision,
            "paths": [sandbox.file("extra.mp4").display().to_string()]
        })),
    );
    let after_add = added["result"]["revision"].as_u64().expect("revision");
    assert_eq!(after_add, revision + 1);
    let assets = added["result"]["assets"].as_array().unwrap();
    assert_eq!(assets.len(), 1);
    assert_eq!(assets[0]["id"], 4);
    assert_eq!(assets[0]["audio"], true);
    assert!(assets[0]["duration"].is_string(), "{}", assets[0]);
    let event = serve.read();
    assert_eq!(event["method"], "project.changed");

    // The same path is not pooled twice and does not bump the revision.
    let again = call(
        &mut serve,
        4,
        "media.add",
        Some(json!({
            "base_revision": after_add,
            "paths": [sandbox.file("extra.mp4").display().to_string()]
        })),
    );
    assert_eq!(again["result"]["revision"], after_add);
    assert_eq!(again["result"]["assets"][0]["id"], 4);

    // The import is one undo entry: the CLI sees the same history.
    let undone = call(
        &mut serve,
        5,
        "undo",
        Some(json!({"base_revision": after_add})),
    );
    assert_eq!(undone["result"]["changed"], true);
    let _ = serve.read(); // project.changed
    let _ = serve.read(); // playhead
    let list = call(&mut serve, 6, "media.list", None);
    assert_eq!(list["result"]["assets"].as_array().unwrap().len(), 3);

    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn media_usage_is_scoped_per_sequence() {
    let sandbox = Sandbox::new();
    sandbox.base();
    // Yank red from sequence 1 and paste it into sequence 2: the same asset
    // id, the same clip id, different sequences.
    sandbox.ok(&["yank", "--clip", "1"]);
    sandbox.ok(&["sequence", "add", "Second"]);
    sandbox.ok(&["sequence", "use", "2"]);
    sandbox.ok(&["paste", "--at", "0"]);
    sandbox.ok(&["sequence", "use", "1"]);
    let mut serve = sandbox.serve();

    let list = call(&mut serve, 1, "media.list", None);
    let red = list["result"]["assets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|asset| {
            asset["path"]
                .as_str()
                .is_some_and(|p| p.ends_with("red.mp4"))
        })
        .expect("red in the pool");
    let mut usage: Vec<(u64, u64)> = red["used_by"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| {
            (
                u["sequence"].as_u64().expect("sequence"),
                u["segment"].as_u64().expect("segment"),
            )
        })
        .collect();
    usage.sort();
    assert_eq!(
        usage,
        vec![(1, 1), (2, 1)],
        "same clip id, different sequences"
    );

    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn media_add_is_atomic_and_refuses_bad_input() {
    let sandbox = Sandbox::new();
    sandbox.base();
    std::fs::copy(sandbox.file("red.mp4"), sandbox.file("extra.mp4")).expect("copy media");
    let mut serve = sandbox.serve();

    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");

    let empty = call(
        &mut serve,
        2,
        "media.add",
        Some(json!({"base_revision": revision, "paths": []})),
    );
    assert_eq!(empty["error"]["code"], -32602);

    // One good path, one missing: nothing is pooled.
    let partial = call(
        &mut serve,
        3,
        "media.add",
        Some(json!({
            "base_revision": revision,
            "paths": [
                sandbox.file("extra.mp4").display().to_string(),
                sandbox.file("missing.mp4").display().to_string()
            ]
        })),
    );
    assert_eq!(partial["error"]["code"], -32602, "{partial}");

    // Exists, but fails to probe: the probe loop must also run before any
    // mutation.
    let probe_fail = call(
        &mut serve,
        4,
        "media.add",
        Some(json!({
            "base_revision": revision,
            "paths": [
                sandbox.file("extra.mp4").display().to_string(),
                sandbox.file("notmedia.txt").display().to_string()
            ]
        })),
    );
    assert_eq!(probe_fail["error"]["code"], -32602, "{probe_fail}");

    let list = call(&mut serve, 5, "media.list", None);
    assert_eq!(list["result"]["assets"].as_array().unwrap().len(), 3);
    assert_eq!(list["result"]["revision"], revision);

    let stale = call(
        &mut serve,
        6,
        "media.add",
        Some(json!({
            "base_revision": revision.saturating_sub(1),
            "paths": [sandbox.file("extra.mp4").display().to_string()]
        })),
    );
    assert_eq!(stale["error"]["code"], -32001);

    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn sequence_canvas_resolves_and_wins_over_video() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");
    let added = call(
        &mut serve,
        2,
        "sequence.add",
        Some(json!({
            "base_revision": revision,
            "name": "Vertical",
            "video": {"width": 640, "height": 480},
            "canvas": "9x16"
        })),
    );
    assert_eq!(added["result"]["sequence"]["video"]["width"], 1080);
    assert_eq!(added["result"]["sequence"]["video"]["height"], 1920);
    // The add queues its two events; drain them before the next request so
    // the next `read` is that request's response, not a stale event.
    assert_eq!(serve.read()["method"], "project.changed");
    assert_eq!(serve.read()["method"], "sequence.changed");

    // The named canvas wins over an explicit video on derive too.
    let derived = call(
        &mut serve,
        3,
        "sequence.derive",
        Some(json!({
            "base_revision": revision + 1,
            "from": 1,
            "name": "Feed",
            "video": {"width": 640, "height": 480},
            "canvas": "4x5"
        })),
    );
    assert_eq!(
        derived["result"]["sequence"]["video"]["width"], 1080,
        "{derived}"
    );
    assert_eq!(derived["result"]["sequence"]["video"]["height"], 1350);
    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn sequence_fit_round_trips_through_the_server() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");
    let added = call(
        &mut serve,
        2,
        "sequence.add",
        Some(json!({"base_revision": revision, "name": "Vertical", "fit": "contain"})),
    );
    assert_eq!(added["result"]["sequence"]["fit"], "contain");
    let revision = added["result"]["revision"].as_u64().expect("revision");
    assert_eq!(serve.read()["method"], "project.changed");
    assert_eq!(serve.read()["method"], "sequence.changed");

    let fitted = call(
        &mut serve,
        3,
        "sequence.fit",
        Some(json!({"base_revision": revision, "id": 1, "fit": "cover"})),
    );
    assert_eq!(fitted["result"]["sequence"]["fit"], "cover");
    assert_eq!(serve.read()["method"], "project.changed");
    assert_eq!(serve.read()["method"], "sequence.changed");

    let listed = call(&mut serve, 4, "sequence.list", None);
    assert_eq!(listed["result"]["sequences"][0]["fit"], "cover");
    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn sequence_audio_source_round_trips_through_the_server() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();

    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");
    let set = call(
        &mut serve,
        2,
        "sequence.audio_source",
        Some(json!({"base_revision": revision, "id": 1, "source": "tracks"})),
    );
    let after = set["result"]["revision"].as_u64().expect("revision");
    assert_eq!(after, revision + 1);
    assert_eq!(set["result"]["sequence"]["audio_source"], "tracks");
    let event = serve.read();
    assert_eq!(event["method"], "project.changed");
    let event = serve.read();
    assert_eq!(event["method"], "sequence.changed");

    let show = call(&mut serve, 3, "project.show", None);
    assert_eq!(show["result"]["sequences"][0]["audio_source"], "tracks");
    let list = call(&mut serve, 4, "sequence.list", None);
    assert_eq!(list["result"]["sequences"][0]["audio_source"], "tracks");

    // A stale CAS token is refused and changes nothing.
    let stale = call(
        &mut serve,
        5,
        "sequence.audio_source",
        Some(json!({"base_revision": revision, "id": 1, "source": "mix"})),
    );
    assert_eq!(stale["error"]["code"], -32001);
}

#[test]
fn sequence_rename_and_remove_round_trip() {
    let sandbox = Sandbox::new();
    sandbox.base();
    sandbox.ok(&[
        "sequence",
        "add",
        "Placeholder",
        "--width",
        "320",
        "--height",
        "240",
    ]);
    let renamed = sandbox.ok(&["sequence", "rename", "2", "Vertical"]);
    assert!(renamed.contains("Vertical"), "{renamed}");
    let listed = sandbox.ok(&["sequence", "ls"]);
    assert!(listed.contains("Vertical"), "{listed}");

    let removed = sandbox.ok(&["sequence", "rm", "2"]);
    assert!(removed.contains("removed"), "{removed}");
    let listed = sandbox.ok(&["sequence", "ls"]);
    assert!(!listed.contains("Vertical"), "{listed}");

    // The last sequence has nowhere to fall back to.
    let out = sandbox.run(&["sequence", "rm", "1"]);
    assert!(
        !out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
