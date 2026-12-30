//! Behaviour: `nile intent` read commands must not write project state.
//!
//! Listing/showing an intent is a read. Loading the session for it must not
//! copy legacy sidecars into `.nile/<project>/`, which a later write would
//! then treat as the current state.

use nle_store::prelude::*;
mod common;

use common::*;

use nle_core::{
    Action, Actor, Anchor, ClipPoint, Expectation, Intent, IntentExpectation, IntentSequence,
    Project, Seconds,
};
use nle_store::IntentStore;
use serde_json::Value;

#[test]
fn intent_read_does_not_migrate_legacy_sidecars() {
    let s = Sandbox::new();
    s.base();
    std::fs::write(s.file("p.history.json"), r#"{"version":30,"stacks":{}}"#)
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

use serde_json::json;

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

/// A dual apply on one sequence (a static crop plus a scale) is two history
/// entries: undo peels the alternate (scale) first, then the primary (crop);
/// redo replays them in apply order.
#[test]
fn a_dual_apply_records_one_undo_per_aspect() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let base = revision(&mut serve);

    let proposed = call_events(
        &mut serve,
        2,
        "intent.propose",
        Some(json!({
            "expert": "clip",
            "expert_version": "0.1",
            "sequence": 1,
            "title": "dual apply",
            "actions": [{
                "action": "add_effect",
                "track": 0,
                "clip": 1,
                "effect": {"Crop": {"x": 10.0, "y": 0.0, "w": 80.0, "h": 100.0}}
            }],
            "alternate": {
                "sequence": 1,
                "actions": [{
                    "action": "add_effect",
                    "track": 0,
                    "clip": 1,
                    "effect": {"Scale": {"w": 90.0, "h": 90.0}}
                }]
            },
            "base_revision": base
        })),
    );
    let id = proposed["result"]["id"].as_u64().expect("intent id");
    approve(&mut serve, id, 3);

    let applied = call_events(
        &mut serve,
        4,
        "intent.apply",
        Some(json!({"id": id, "base_revision": base})),
    );
    let mut revision_now = applied["result"]["revision"]
        .as_u64()
        .expect("revision after apply");
    let history = call_events(&mut serve, 5, "history.list", Some(json!({"sequence": 1})));
    assert_eq!(history["result"]["depth"], 2, "{history}");
    assert_eq!(
        effect_kinds(&mut serve, 15),
        ["Crop", "Scale"],
        "apply order"
    );
    assert_eq!(
        history["result"]["entries"].as_array().map(Vec::len),
        Some(2),
        "{history}"
    );

    for (n, expected) in [(6, 1), (7, 0)] {
        let undone = call_events(
            &mut serve,
            n,
            "undo",
            Some(json!({"base_revision": revision_now})),
        );
        revision_now = undone["result"]["revision"]
            .as_u64()
            .expect("revision after undo");
        let list = call_events(
            &mut serve,
            n + 10,
            "history.list",
            Some(json!({"sequence": 1})),
        );
        assert_eq!(list["result"]["depth"], expected, "{list}");
        let want: &[&str] = if expected == 1 { &["Crop"] } else { &[] };
        assert_eq!(effect_kinds(&mut serve, n + 20), want, "undo order");
    }

    for (n, expected) in [(8, 1), (9, 2)] {
        let redone = call_events(
            &mut serve,
            n,
            "redo",
            Some(json!({"base_revision": revision_now})),
        );
        revision_now = redone["result"]["revision"]
            .as_u64()
            .expect("revision after redo");
        let list = call_events(
            &mut serve,
            n + 10,
            "history.list",
            Some(json!({"sequence": 1})),
        );
        assert_eq!(list["result"]["depth"], expected, "{list}");
        let want: &[&str] = if expected == 1 {
            &["Crop"]
        } else {
            &["Crop", "Scale"]
        };
        assert_eq!(effect_kinds(&mut serve, n + 20), want, "redo order");
    }
}

/// The effect enum keys on the active clip, in order.
fn effect_kinds(serve: &mut common::Serve, n: u64) -> Vec<String> {
    let show = call_events(serve, n, "project.show", None);
    show["result"]["sequences"]
        .as_array()
        .and_then(|sequences| sequences.iter().find(|seq| seq["id"] == 1))
        .and_then(|seq| seq["timeline"]["tracks"][0]["segments"][0]["Clip"]["effects"].as_array())
        .map(|effects| {
            effects
                .iter()
                .filter_map(|effect| effect.as_object())
                .filter_map(|object| object.keys().next().cloned())
                .collect()
        })
        .unwrap_or_default()
}

fn preview_intent(sandbox: &Sandbox) -> Intent {
    let project = Project::load(&sandbox.file(P)).expect("project");
    let mut intent = Intent::proposed(
        "clip".into(),
        "0.1".into(),
        Actor::Agent("clip/0.1".into()),
        1,
        "Preview a split".into(),
        project.revision,
    );
    intent.brief = "split the opener so the check can see both halves".into();
    intent.actions = vec![Action::Split { track: 0, at: 1.0 }];
    intent.expectations = vec![IntentExpectation {
        anchor: Anchor::Timeline {
            start: ClipPoint {
                clip: 1,
                source: Seconds::from_integer(0),
            },
            end: ClipPoint {
                clip: 1,
                source: Seconds::from_integer(1),
            },
        },
        expect: Expectation::Cam {
            asset: Some(1),
            group: None,
            tolerance_frames: 0,
        },
    }];
    IntentStore::at(&sandbox.file(P))
        .create(intent)
        .expect("store intent")
}

fn snapshot_tree(dir: &std::path::Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let mut files = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries {
            let entry = entry.expect("entry");
            let path = entry.path();
            if path.is_dir() {
                files.extend(snapshot_tree(&path));
            } else {
                files.push((path.clone(), std::fs::read(&path).expect("read state file")));
            }
        }
    }
    files.sort();
    files
}

#[test]
fn intent_preview_prints_evidence_without_writing_and_refuses_stale_bases() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let intent = preview_intent(&sandbox);
    let id = intent.id.to_string();

    let project_before = std::fs::read(sandbox.file(P)).expect("project bytes");
    let state_before = snapshot_tree(&sandbox.path().join(".nile"));
    let revision = Project::load(&sandbox.file(P)).expect("project").revision;

    let human = sandbox.ok(&["intent", "preview", &id]);
    assert!(human.contains("intent preview —"), "{human}");
    assert!(
        human.contains("provenance: intent #1 by clip/0.1 · agent:clip/0.1 · base revision"),
        "{human}"
    );
    assert!(human.contains("diff:"), "{human}");
    assert!(human.contains("sequence #1:"), "{human}");
    assert!(human.contains("track 0:"), "{human}");
    assert!(human.contains("playhead:"), "{human}");
    assert!(human.contains("expectations:"), "{human}");
    assert!(human.contains("✓ pass #1 cam on sequence #1"), "{human}");
    assert!(human.contains("evidence refs:"), "{human}");
    assert!(human.contains("stills:"), "{human}");
    assert!(human.contains("contact sheet:"), "{human}");
    assert!(human.contains("audio summaries:"), "{human}");
    assert!(human.contains("projected reports:"), "{human}");

    let json: Value = serde_json::from_str(&sandbox.ok(&["intent", "preview", &id, "--json"]))
        .expect("preview json");
    assert!(
        json["desc"]
            .as_str()
            .is_some_and(|desc| desc.contains("split clip #1")),
        "{json}"
    );
    assert_eq!(json["revision"], revision);
    assert_eq!(json["anchor"], "0/1");
    assert_eq!(json["changed"], true);
    assert_eq!(
        json["diff"]["annotations_added"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(json["evidence"]["provenance"]["intent"], 1);
    assert_eq!(json["evidence"]["provenance"]["expert"], "clip");
    assert_eq!(json["evidence"]["provenance"]["expert_version"], "0.1");
    assert_eq!(
        json["evidence"]["provenance"]["actor"],
        serde_json::json!({"Agent": "clip/0.1"})
    );
    assert_eq!(json["evidence"]["provenance"]["base_revision"], revision);
    let sequence = &json["evidence"]["diff"]["sequences"][0];
    assert_eq!(sequence["sequence"], 1);
    assert_eq!(sequence["duration_delta"], "0/1");
    assert_eq!(sequence["tracks"][0]["track"], 0);
    assert_eq!(
        sequence["tracks"][0]["added_clips"]
            .as_array()
            .map(Vec::len),
        Some(1),
        "{sequence}"
    );
    assert_eq!(
        sequence["tracks"][0]["changed_clips"]
            .as_array()
            .map(Vec::len),
        Some(1),
        "{sequence}"
    );
    let playhead = &json["evidence"]["diff"]["playhead"];
    assert_eq!(playhead["anchor"]["on"], "clip");
    assert_eq!(playhead["anchor"]["clip"], 1);
    let verdict = &json["evidence"]["expectations"][0];
    assert_eq!(verdict["sequence"], 1);
    assert_eq!(verdict["check"], "cam");
    assert_eq!(verdict["result"], "pass");
    assert!(
        json["evidence"]["refs"]["stills"]
            .as_array()
            .is_some_and(|stills| !stills.is_empty() && stills.len() <= 8),
        "{json}"
    );
    assert_eq!(json["evidence"]["refs"]["contact_sheet"]["columns"], 3);
    assert_eq!(json["evidence"]["refs"]["audio_summary"][0]["sequence"], 1);
    assert_eq!(json["evidence"]["refs"]["reports"][0]["sequence"], 1);
    assert_eq!(json["evidence"]["refs"]["reports"][0]["expectations"], 1);

    assert_eq!(
        std::fs::read(sandbox.file(P)).expect("project bytes"),
        project_before,
        "preview did not touch nile.json"
    );
    assert_eq!(
        snapshot_tree(&sandbox.path().join(".nile")),
        state_before,
        "preview did not write state"
    );
    assert_eq!(
        Project::load(&sandbox.file(P)).expect("project").revision,
        revision
    );

    // Any project write moves the revision: preview refuses before simulating.
    sandbox.ok(&["sequence", "add", "Elsewhere"]);
    let changed = Project::load(&sandbox.file(P)).expect("project after add");
    assert_ne!(changed.revision, revision);
    let before_refusal = std::fs::read(sandbox.file(P)).expect("project bytes");
    for args in [
        vec!["intent", "preview", &id],
        vec!["intent", "preview", &id, "--json"],
    ] {
        let refused = sandbox.err(&args);
        assert!(
            refused.contains("revision conflict")
                && refused.contains(&format!("built on {revision}"))
                && refused.contains(&format!("project is at {}", changed.revision)),
            "{refused}"
        );
    }
    assert_eq!(
        std::fs::read(sandbox.file(P)).expect("project bytes"),
        before_refusal,
        "a refused preview did not touch nile.json"
    );
}

#[test]
fn intent_preview_json_playhead_uses_hypothetical_sequence_fps() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let project = Project::load(&sandbox.file(P)).expect("project");
    let mut intent = Intent::proposed(
        "clip".into(),
        "0.1".into(),
        Actor::Agent("clip/0.1".into()),
        1,
        "Preview at 24 fps".into(),
        project.revision,
    );
    intent.sequence_plan = Some(IntentSequence::Derive {
        from: 1,
        name: "24 fps copy".into(),
        video: None,
        canvas: None,
        fit: None,
        fps: Some(Seconds::from_integer(24)),
        preset: None,
        audio_source: None,
        force: false,
    });
    intent.actions = vec![Action::DeleteRange {
        track: 0,
        start: 1,
        end: 1,
        ripple: true,
    }];
    let store = IntentStore::at(&sandbox.file(P));
    let intent = store.create(intent).expect("store intent");
    let id = intent.id.to_string();

    let json: Value = serde_json::from_str(&sandbox.ok(&["intent", "preview", &id, "--json"]))
        .expect("preview json");
    assert_eq!(
        json["playhead"], "2/1",
        "48 frames at the derived 24 fps sequence, not the live 30 fps sequence: {json}"
    );
    assert_eq!(
        json["evidence"]["diff"]["playhead"]["explicit"], "2/1",
        "{json}"
    );
    assert_eq!(
        json["evidence"]["diff"]["playhead"]["after"], "2/1",
        "{json}"
    );
    assert_eq!(json["evidence"]["diff"]["playhead"]["sequence_after"], 2);
    assert_eq!(
        Project::load(&sandbox.file(P)).expect("project").revision,
        project.revision,
        "preview is a read"
    );
}

#[test]
fn direct_applied_intent_reports_approval_not_required() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let base = revision(&mut serve);
    let id = propose(&mut serve, 2, base, 1.0);
    let applied = call_events(
        &mut serve,
        3,
        "intent.apply",
        Some(json!({"id": id, "base_revision": base})),
    );
    assert_eq!(applied["result"]["intent"]["state"], "applied", "{applied}");
    drop(serve);
    let shown = sandbox.ok(&["intent", "show", &id.to_string()]);
    assert!(shown.contains("not required"), "{shown}");
    assert!(!shown.contains("approved by human"), "{shown}");
}
