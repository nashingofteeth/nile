//! `nile serve` intent lifecycle: propose, preview, approve/skip/reject,
//! CAS, one undo, and the expectations an apply attaches.

use nle_store::prelude::*;
mod common;

use common::rpc::{active, call};
use common::{P, Sandbox};
use serde_json::json;

fn hello_revision(serve: &mut common::Serve) -> u64 {
    call(serve, 1, "hello", None)["result"]["revision"]
        .as_u64()
        .expect("revision")
}

fn propose(serve: &mut common::Serve, id: u64, revision: u64) -> u64 {
    let reply = call(
        serve,
        id,
        "intent.propose",
        Some(json!({
            "expert": "clip",
            "expert_version": "0.1",
            "sequence": 0,
            "title": "Cut the opener",
            "brief": "keep the best take",
            "sequence_plan": {"kind": "derive", "from": 1, "name": "Intent copy"},
            "actions": [{"action": "split", "track": 0, "at": 1.0}],
            "expectations": [{
                "anchor": {
                    "on": "timeline",
                    "start": {"clip": 1, "source": "0/1"},
                    "end": {"clip": 1, "source": "1/1"}
                },
                "expect": {"check": "cam", "asset": 1, "tolerance_frames": 0}
            }],
            "base_revision": revision
        })),
    );
    assert_eq!(reply["result"]["state"], "proposed", "{reply}");
    assert_eq!(reply["result"]["expert"], "clip");
    assert_eq!(reply["result"]["actor"], json!({"Agent": "clip/0.1"}));
    assert_eq!(reply["result"]["base_revision"], revision);
    reply["result"]["id"].as_u64().expect("intent id")
}

#[test]
fn an_intent_is_proposed_previewed_approved_and_applied_once() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let revision = hello_revision(&mut serve);
    let id = propose(&mut serve, 2, revision);

    // Store writes (including human review) do not move the project revision.
    let approved = call(
        &mut serve,
        18,
        "intent.approve",
        Some(json!({"id": id, "by": "Human"})),
    );
    assert_eq!(approved["result"]["state"], "approved");
    assert_eq!(hello_revision(&mut serve), revision);
    let list = call(&mut serve, 3, "intent.list", None);
    assert_eq!(list["result"]["intents"].as_array().unwrap().len(), 1);
    assert_eq!(list["result"]["intents"][0]["id"], id);
    assert_eq!(hello_revision(&mut serve), revision);
    let shown = call(&mut serve, 4, "intent.get", Some(json!({"id": id})));
    assert_eq!(shown["result"]["title"], "Cut the opener");
    assert_eq!(shown["result"]["brief"], "keep the best take");

    // Preview simulates the derive+split+expectation without writing.
    let preview = call(&mut serve, 5, "intent.preview", Some(json!({"id": id})));
    assert_eq!(preview["result"]["changed"], true);
    assert_eq!(
        preview["result"]["diff"]["sequences_added"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let show = call(&mut serve, 6, "project.show", None);
    assert_eq!(show["result"]["revision"], revision, "preview did not save");
    assert_eq!(show["result"]["sequences"].as_array().unwrap().len(), 1);
    assert_eq!(
        preview["result"]["anchor"],
        active(&show["result"])["playhead"],
        "intent.preview reports the stored-playhead anchor like action.preview: {preview}"
    );

    // The intent preview carries the pure evidence bundle: provenance, the
    // detailed diff/playhead anchor, evaluated expectations and bounded refs.
    let evidence = &preview["result"]["evidence"];
    assert_eq!(evidence["provenance"]["intent"], id, "{evidence}");
    assert_eq!(evidence["provenance"]["expert"], "clip");
    assert_eq!(evidence["provenance"]["expert_version"], "0.1");
    assert_eq!(
        evidence["provenance"]["actor"],
        json!({"Agent": "clip/0.1"})
    );
    assert_eq!(evidence["provenance"]["base_revision"], revision);
    let sequences = evidence["diff"]["sequences"].as_array().expect("sequences");
    assert_eq!(sequences.len(), 1, "{evidence}");
    assert_eq!(sequences[0]["sequence"], 2);
    assert!(sequences[0].get("before_duration").is_none());
    assert_eq!(sequences[0]["after_duration"], "6/1");
    assert_eq!(sequences[0]["duration_delta"], "6/1");
    assert_eq!(
        sequences[0]["tracks"][0]["added_clips"]
            .as_array()
            .map(Vec::len),
        Some(4),
        "the derived copy's three clips plus the split: {evidence}"
    );
    let playhead = &evidence["diff"]["playhead"];
    assert_eq!(playhead["sequence_before"], 1);
    assert_eq!(playhead["sequence_after"], 2);
    assert_eq!(playhead["moved"], true);
    assert_eq!(playhead["anchor"]["on"], "clip");
    assert_eq!(playhead["anchor"]["clip"], 1);
    assert_eq!(playhead["anchor"]["source"], "0/1");
    let verdict = &evidence["expectations"][0];
    assert_eq!(verdict["sequence"], 2);
    assert_eq!(verdict["check"], "cam");
    assert_eq!(verdict["result"], "pass");
    let stills = evidence["refs"]["stills"].as_array().expect("stills");
    assert!(
        !stills.is_empty() && stills.len() <= 8,
        "bounded timestamped stills: {evidence}"
    );
    assert_eq!(evidence["refs"]["contact_sheet"]["columns"], 3);
    assert_eq!(
        evidence["refs"]["audio_summary"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(evidence["refs"]["reports"][0]["sequence"], 2);
    assert_eq!(evidence["refs"]["reports"][0]["expectations"], 1);

    // Agents may propose but never approve, skip or reject; direct apply is
    // the default expert path (no human approval step).
    for (n, method) in [
        (8, "intent.approve"),
        (9, "intent.skip"),
        (10, "intent.reject"),
    ] {
        let reply = call(
            &mut serve,
            n,
            method,
            Some(json!({"id": id, "by": {"Agent": "clip/0.1"}, "reason": "trust me"})),
        );
        assert_eq!(reply["error"]["code"], -32602, "{method}: {reply}");
    }

    // Request CAS is checked before the model is touched.
    let stale = call(
        &mut serve,
        11,
        "intent.apply",
        Some(json!({"id": id, "base_revision": revision - 1})),
    );
    assert_eq!(stale["error"]["code"], -32001, "{stale}");

    let applied = call(
        &mut serve,
        12,
        "intent.apply",
        Some(json!({"id": id, "base_revision": revision})),
    );
    assert_eq!(applied["result"]["intent"]["state"], "applied", "{applied}");
    assert_eq!(applied["result"]["changed"], true);
    assert_eq!(applied["result"]["depth"], 1);
    let after = applied["result"]["revision"].as_u64().expect("revision");
    assert!(after > revision);

    assert_eq!(serve.read()["method"], "project.changed");
    let event = serve.read();
    assert_eq!(event["method"], "sequence.changed");
    assert_eq!(event["params"]["active"], 2);

    let history = call(&mut serve, 13, "history.list", Some(json!({"sequence": 2})));
    let entries = history["result"]["entries"].as_array().expect("entries");
    assert_eq!(
        entries[0]["provenance"]["actor"],
        json!({"Agent": "clip/0.1"}),
        "intent apply records the intent actor, not the session actor: {history}"
    );
    let show = call(&mut serve, 14, "project.show", None);
    assert_eq!(show["result"]["active"], 2);
    assert_eq!(show["result"]["sequences"].as_array().unwrap().len(), 2);
    assert_eq!(active(&show["result"])["name"], "Intent copy");
    let annotations = show["result"]["annotations"]
        .as_array()
        .expect("annotations");
    assert_eq!(annotations.len(), 1);
    assert_eq!(annotations[0]["sequence"], 2);
    assert_eq!(
        annotations[0]["provenance"]["actor"],
        json!({"Agent": "clip/0.1"}),
        "expectation provenance follows the intent actor"
    );
    assert_eq!(annotations[0]["kind"]["kind"], "expectation");
    assert_eq!(annotations[0]["kind"]["expect"]["check"], "cam");
    let clips = active(&show["result"])["timeline"]["tracks"][0]["segments"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|segment| segment.get("Clip").is_some())
        .count();
    assert_eq!(clips, 4, "the source's 3 clips plus the split");

    // A second apply is refused before the model is touched.
    let again = call(
        &mut serve,
        14,
        "intent.apply",
        Some(json!({"id": id, "base_revision": after})),
    );
    assert_eq!(again["error"]["code"], -32602, "{again}");

    // One undo reverses the split and the expectation on the new sequence.
    let undone = call(
        &mut serve,
        15,
        "undo",
        Some(json!({"base_revision": after})),
    );
    assert_eq!(undone["result"]["depth"], 0);
    assert_eq!(serve.read()["method"], "project.changed");
    assert_eq!(serve.read()["method"], "playhead");
    let show = call(&mut serve, 16, "project.show", None);
    assert_eq!(show["result"]["active"], 2);
    assert_eq!(show["result"]["annotations"].as_array().unwrap().len(), 0);
    assert_eq!(show["result"]["sequences"].as_array().unwrap().len(), 2);
    let clips = active(&show["result"])["timeline"]["tracks"][0]["segments"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|segment| segment.get("Clip").is_some())
        .count();
    assert_eq!(clips, 3, "undo restored the pre-apply timeline");

    // The list still reports the applied record after the undo.
    let list = call(&mut serve, 17, "intent.list", None);
    assert_eq!(list["result"]["intents"][0]["state"], "applied");
}

#[test]
fn a_moved_project_refuses_an_intent_built_on_an_older_revision() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let revision = hello_revision(&mut serve);
    let id = propose(&mut serve, 2, revision);
    let approved = call(
        &mut serve,
        3,
        "intent.approve",
        Some(json!({"id": id, "by": "Human"})),
    );
    assert_eq!(approved["result"]["state"], "approved");

    // A model write moves the live revision away from the proposal baseline.
    let added = call(
        &mut serve,
        4,
        "sequence.add",
        Some(json!({"base_revision": revision, "name": "Elsewhere"})),
    );
    let moved = added["result"]["revision"].as_u64().expect("revision");
    assert_ne!(moved, revision);
    assert_eq!(serve.read()["method"], "project.changed");
    assert_eq!(serve.read()["method"], "sequence.changed");

    // The request token is current, but the intent's own baseline is stale.
    // Preview refuses with the same typed conflict before simulating.
    let stale_preview = call(&mut serve, 50, "intent.preview", Some(json!({"id": id})));
    assert_eq!(stale_preview["error"]["code"], -32001, "{stale_preview}");
    assert_eq!(stale_preview["error"]["data"]["expected"], revision);
    assert_eq!(stale_preview["error"]["data"]["actual"], moved);
    assert_eq!(stale_preview["error"]["data"]["intent"], id);
    assert!(
        stale_preview["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains(&id.to_string())),
        "{stale_preview}"
    );
    let refused = call(
        &mut serve,
        5,
        "intent.apply",
        Some(json!({"id": id, "base_revision": moved})),
    );
    assert_eq!(refused["error"]["code"], -32001, "{refused}");
    assert_eq!(refused["error"]["data"]["expected"], revision);
    assert_eq!(refused["error"]["data"]["actual"], moved);
    assert_eq!(refused["error"]["data"]["intent"], id);

    let show = call(&mut serve, 6, "project.show", None);
    assert_eq!(show["result"]["sequences"].as_array().unwrap().len(), 2);
    assert_eq!(show["result"]["annotations"].as_array().unwrap().len(), 0);
}

#[test]
fn a_human_skip_and_a_policy_skip_unlock_apply() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let revision = hello_revision(&mut serve);
    let first = propose(&mut serve, 2, revision);
    let skipped = call(
        &mut serve,
        3,
        "intent.skip",
        Some(json!({"id": first, "by": "Human", "reason": "reviewed"})),
    );
    assert_eq!(skipped["result"]["state"], "approved");
    assert_eq!(skipped["result"]["approval"]["skipped"], true);
    assert_eq!(skipped["result"]["approval"]["reason"], "reviewed");

    let applied = call(
        &mut serve,
        4,
        "intent.apply",
        Some(json!({"id": first, "base_revision": revision})),
    );
    assert_eq!(applied["result"]["intent"]["state"], "applied");
    assert_eq!(serve.read()["method"], "project.changed");
    assert_eq!(serve.read()["method"], "sequence.changed");

    // A named policy actor needs a configured policy that names the expert.
    let moved = hello_revision(&mut serve);
    let second = propose(&mut serve, 5, moved);
    let refused = call(
        &mut serve,
        6,
        "intent.skip",
        Some(json!({"id": second, "by": {"Policy": "nightly"}, "reason": "night"})),
    );
    assert_eq!(refused["error"]["code"], -32602, "{refused}");
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap()
            .contains("nightly")
    );
}

#[test]
fn the_cli_lists_reviews_and_applies_one_intent() {
    use nle_core::{Action, Actor, Intent, IntentSequence, Project};

    let sandbox = Sandbox::new();
    sandbox.base();
    let project = Project::load(&sandbox.file(P)).expect("project");
    let mut intent = Intent::proposed(
        "clip".into(),
        "0.1".into(),
        Actor::Agent("clip/0.1".into()),
        0,
        "CLI apply".into(),
        project.revision,
    );
    intent.sequence_plan = Some(IntentSequence::Derive {
        from: 1,
        name: "CLI copy".into(),
        video: None,
        canvas: None,
        fit: None,
        fps: None,
        preset: None,
        audio_source: None,
        force: false,
    });
    intent.actions = vec![Action::Split { track: 0, at: 1.0 }];
    let store = nle_store::IntentStore::at(&sandbox.file(P));
    let intent = store.create(intent).expect("store intent");

    let listed = sandbox.ok(&["intent", "ls"]);
    assert!(listed.contains("CLI apply"), "{listed}");
    assert!(listed.contains("not required"), "{listed}");
    let shown = sandbox.ok(&["intent", "show", &intent.id.to_string()]);
    assert!(shown.contains("CLI copy"), "{shown}");
    assert_eq!(
        store.get(intent.id).unwrap().state,
        nle_core::IntentState::Proposed
    );

    let applied = sandbox.ok(&["intent", "apply", &intent.id.to_string()]);
    assert!(applied.contains("applied"), "{applied}");
    let after = Project::load(&sandbox.file(P)).expect("project");
    assert_eq!(after.sequences.len(), 2);
    assert_eq!(after.annotations.len(), 0, "this intent has no expectation");
    assert_eq!(after.active_id(), 2);

    // The CLI path persisted the history, so a shell undo reverses it.
    sandbox.ok(&["undo"]);
    let undone = Project::load(&sandbox.file(P)).expect("project");
    assert_eq!(undone.active_id(), 2);
    assert_eq!(undone.sequences.len(), 2);
    let clips = undone.sequence(2).unwrap().timeline.tracks[0]
        .segments
        .iter()
        .filter(|segment| matches!(segment, nle_core::timeline::Segment::Clip(_)))
        .count();
    assert_eq!(clips, 3);
}

#[cfg(unix)]
#[test]
fn a_failed_cli_intent_store_save_surfaces_the_saved_project_update() {
    use nle_core::{Action, Actor, Intent, IntentSequence, IntentState, Project};
    use std::os::unix::fs::PermissionsExt;

    let sandbox = Sandbox::new();
    sandbox.base();
    let project = Project::load(&sandbox.file(P)).expect("project");
    let mut intent = Intent::proposed(
        "clip".into(),
        "0.1".into(),
        Actor::Agent("clip/0.1".into()),
        1,
        "CLI apply failure".into(),
        project.revision,
    );
    intent.sequence_plan = Some(IntentSequence::Derive {
        from: 1,
        name: "CLI copy".into(),
        video: None,
        canvas: None,
        fit: None,
        fps: None,
        preset: None,
        audio_source: None,
        force: false,
    });
    intent.actions = vec![Action::Split { track: 0, at: 1.0 }];
    let store = nle_store::IntentStore::at(&sandbox.file(P));
    let intent = store.create(intent).expect("store intent");
    let approved = sandbox.ok(&["intent", "approve", &intent.id.to_string()]);
    assert!(approved.contains("approved"), "{approved}");

    let store_dir = sandbox.state_dir().join("intents");
    let original = std::fs::metadata(&store_dir)
        .expect("intent store dir")
        .permissions();
    std::fs::set_permissions(&store_dir, std::fs::Permissions::from_mode(0o555))
        .expect("make the intent store read-only");
    let out = sandbox.run(&["intent", "apply", &intent.id.to_string()]);
    std::fs::set_permissions(&store_dir, original).expect("restore the intent store dir");

    let text = common::merged(&out);
    assert!(out.status.success(), "saved update is surfaced: {text}");
    assert!(
        text.contains("project update saved, but intent store was not updated"),
        "{text}"
    );
    let after = Project::load(&sandbox.file(P)).expect("project after apply");
    assert_eq!(after.sequences.len(), 2, "the plan was saved");
    assert_eq!(
        store.get(intent.id).expect("stored intent").state,
        IntentState::Approved,
        "the store still shows the pre-apply state for inspection"
    );
}

#[cfg(unix)]
struct KillOnDrop(std::process::Child);
#[cfg(unix)]
impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The CLI connected to a live socket session must print the server's
/// post-save warning too, not only the direct-session path.
#[cfg(unix)]
#[test]
fn a_failed_remote_session_intent_store_save_surfaces_the_warning() {
    use nle_core::{Action, Actor, Intent, IntentSequence, IntentState, Project};
    use std::os::unix::fs::PermissionsExt;

    let sandbox = Sandbox::new();
    sandbox.base();
    let project = Project::load(&sandbox.file(P)).expect("project");
    let mut intent = Intent::proposed(
        "clip".into(),
        "0.1".into(),
        Actor::Agent("clip/0.1".into()),
        1,
        "Remote apply failure".into(),
        project.revision,
    );
    intent.sequence_plan = Some(IntentSequence::Derive {
        from: 1,
        name: "Remote copy".into(),
        video: None,
        canvas: None,
        fit: None,
        fps: None,
        preset: None,
        audio_source: None,
        force: false,
    });
    intent.actions = vec![Action::Split { track: 0, at: 1.0 }];
    let store = nle_store::IntentStore::at(&sandbox.file(P));
    let intent = store.create(intent).expect("store intent");
    let approved = sandbox.ok(&["intent", "approve", &intent.id.to_string()]);
    assert!(approved.contains("approved"), "{approved}");

    let _server = KillOnDrop(common::spawn_socket_server(&sandbox, &[]));
    let store_dir = sandbox.state_dir().join("intents");
    let original = std::fs::metadata(&store_dir)
        .expect("intent store dir")
        .permissions();
    std::fs::set_permissions(&store_dir, std::fs::Permissions::from_mode(0o555))
        .expect("make the intent store read-only");
    let out = sandbox.run(&["intent", "apply", &intent.id.to_string()]);
    std::fs::set_permissions(&store_dir, original).expect("restore the intent store dir");

    let text = common::merged(&out);
    assert!(out.status.success(), "saved update is surfaced: {text}");
    assert!(
        text.contains("project update saved, but intent store was not updated"),
        "the remote session forwards the server warning: {text}"
    );
    let after = Project::load(&sandbox.file(P)).expect("project after apply");
    assert_eq!(after.sequences.len(), 2, "the plan was saved");
    assert_eq!(
        store.get(intent.id).expect("stored intent").state,
        IntentState::Approved,
        "the store still shows the pre-apply state for inspection"
    );
}

#[test]
fn a_configured_policy_skip_unlocks_apply() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let state = sandbox.state_dir();
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(
        state.join("approval.json"),
        r#"{"version":1,"default_required":true,"skip_by":["human","policy"],
            "policies":[{"id":"nightly","expert":"clip","reason":"read-only review",
            "created_by":"Human","created_at":0}]}"#,
    )
    .unwrap();
    let mut serve = sandbox.serve();
    let revision = hello_revision(&mut serve);
    let id = propose(&mut serve, 2, revision);
    let skipped = call(
        &mut serve,
        3,
        "intent.skip",
        Some(json!({"id": id, "by": {"Policy": "nightly"}, "reason": "nightly review"})),
    );
    assert_eq!(skipped["result"]["state"], "approved", "{skipped}");
    assert_eq!(skipped["result"]["approval"]["skipped"], true);
    let applied = call(
        &mut serve,
        4,
        "intent.apply",
        Some(json!({"id": id, "base_revision": revision})),
    );
    assert_eq!(applied["result"]["changed"], true, "{applied}");
}

/// An alternate-only sequence plan still created a sequence, so it must emit
/// `sequence.changed` just like a primary plan.
#[test]
fn an_alternate_sequence_plan_emits_sequence_changed() {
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
            "title": "Alternate plan",
            "brief": "only the alternate creates",
            "alternate": {
                "sequence": 0,
                "sequence_plan": {"kind": "create", "name": "Alt sequence"},
                "actions": [],
                "expectations": []
            },
            "base_revision": revision
        })),
    );
    let id = proposed["result"]["id"].as_u64().expect("intent id");
    let approved = call(
        &mut serve,
        3,
        "intent.approve",
        Some(json!({"id": id, "by": "Human"})),
    );
    assert_eq!(approved["result"]["state"], "approved", "{approved}");
    let applied = call(
        &mut serve,
        4,
        "intent.apply",
        Some(json!({"id": id, "base_revision": revision})),
    );
    assert_eq!(
        applied["result"]["sequences"].as_array().unwrap().len(),
        1,
        "{applied}"
    );
    assert_eq!(serve.read()["method"], "project.changed");
    let event = serve.read();
    assert_eq!(
        event["method"], "sequence.changed",
        "an alternate-only plan still creates a sequence: {event}"
    );
    assert!(serve.finish().success(), "serve exits cleanly");
}

/// The project write is durable before the final store update. A failed
/// store write must not turn the saved update into an error reply that drops
/// its events; the reply carries a warning and the store keeps the old state
/// for a person to inspect.
#[cfg(unix)]
#[test]
fn a_failed_intent_store_save_surfaces_the_saved_project_update() {
    use std::os::unix::fs::PermissionsExt;

    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let revision = hello_revision(&mut serve);
    let id = propose(&mut serve, 2, revision);
    let approved = call(
        &mut serve,
        3,
        "intent.approve",
        Some(json!({"id": id, "by": "Human"})),
    );
    assert_eq!(approved["result"]["state"], "approved", "{approved}");

    let store_dir = sandbox.state_dir().join("intents");
    let original = std::fs::metadata(&store_dir)
        .expect("intent store dir")
        .permissions();
    std::fs::set_permissions(&store_dir, std::fs::Permissions::from_mode(0o555))
        .expect("make the intent store read-only");
    let applied = call(
        &mut serve,
        4,
        "intent.apply",
        Some(json!({"id": id, "base_revision": revision})),
    );
    std::fs::set_permissions(&store_dir, original).expect("restore the intent store dir");

    assert!(
        applied.get("error").is_none(),
        "the durable project update is surfaced: {applied}"
    );
    let warnings = applied["result"]["warnings"]
        .as_array()
        .expect("the store failure is a warning");
    assert!(
        warnings
            .iter()
            .any(|warning| warning.as_str().is_some_and(|w| w.contains("intent store"))),
        "{applied}"
    );
    assert_eq!(
        applied["result"]["intent"]["state"], "approved",
        "the reply carries the stored pre-apply state when the store was not updated: {applied}"
    );
    assert_eq!(serve.read()["method"], "project.changed");
    assert_eq!(serve.read()["method"], "sequence.changed");

    let after = call(&mut serve, 5, "project.show", None);
    assert_eq!(
        after["result"]["revision"], applied["result"]["revision"],
        "the saved project revision is visible"
    );
    assert_eq!(
        active(&after["result"])["name"],
        "Intent copy",
        "the saved edit is visible in the project"
    );
    let stored = call(&mut serve, 6, "intent.get", Some(json!({"id": id})));
    assert_eq!(
        stored["result"]["state"], "approved",
        "the store still shows the pre-apply state for inspection: {stored}"
    );
    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn a_policy_free_proposal_applies_without_approval() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let state = sandbox.state_dir();
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(
        state.join("approval.json"),
        r#"{"version":1,"default_required":false,"skip_by":["human","policy"],"policies":[]}"#,
    )
    .unwrap();
    let mut serve = sandbox.serve();
    let revision = hello_revision(&mut serve);
    let id = propose(&mut serve, 2, revision);
    let applied = call(
        &mut serve,
        3,
        "intent.apply",
        Some(json!({"id": id, "base_revision": revision})),
    );
    assert_eq!(applied["result"]["changed"], true, "{applied}");
}

#[test]
fn the_cli_shows_the_alternate_work() {
    use nle_core::{Action, Actor, Intent, IntentScope, IntentSequence, IntentWork, Project};

    let sandbox = Sandbox::new();
    sandbox.base();
    let project = Project::load(&sandbox.file(P)).expect("project");
    let mut intent = Intent::proposed(
        "clip".into(),
        "0.1".into(),
        Actor::Agent("clip/0.1".into()),
        1,
        "Dual aspect".into(),
        project.revision,
    );
    intent.alternate = Some(IntentWork {
        sequence_plan: Some(IntentSequence::Create {
            name: "Alternate".into(),
            fps: None,
            video: None,
            canvas: None,
            fit: None,
            preset: None,
            audio_source: None,
        }),
        sequence: 0,
        actions: vec![Action::Undo],
        expectations: Vec::new(),
        scope: IntentScope::default(),
        payload: serde_json::json!({"aspect": "16x9"}),
    });
    let store = nle_store::IntentStore::at(&sandbox.file(P));
    let intent = store.create(intent).expect("store intent");

    let listed = sandbox.ok(&["intent", "ls"]);
    assert!(
        listed.contains("alt new: 1 action(s), 0 expectation(s) · sequence step"),
        "{listed}"
    );
    let shown = sandbox.ok(&["intent", "show", &intent.id.to_string()]);
    assert!(shown.contains("alternate (new sequence):"), "{shown}");
    assert!(shown.contains("16x9"), "{shown}");
}

#[test]
fn the_cli_shows_a_no_plan_alternate_target() {
    use nle_core::{Action, Actor, Intent, IntentScope, IntentWork, Project};

    let sandbox = Sandbox::new();
    sandbox.base();
    let project = Project::load(&sandbox.file(P)).expect("project");
    let mut intent = Intent::proposed(
        "clip".into(),
        "0.1".into(),
        Actor::Agent("clip/0.1".into()),
        1,
        "Dual aspect".into(),
        project.revision,
    );
    intent.alternate = Some(IntentWork {
        sequence_plan: None,
        sequence: 2,
        actions: vec![Action::Undo],
        expectations: Vec::new(),
        scope: IntentScope::default(),
        payload: serde_json::json!({"aspect": "16x9"}),
    });
    let store = nle_store::IntentStore::at(&sandbox.file(P));
    let intent = store.create(intent).expect("store intent");

    let listed = sandbox.ok(&["intent", "ls"]);
    assert!(
        listed.contains("alt seq 2: 1 action(s), 0 expectation(s)"),
        "{listed}"
    );
    let shown = sandbox.ok(&["intent", "show", &intent.id.to_string()]);
    assert!(shown.contains("alternate (sequence 2):"), "{shown}");
}

#[test]
fn a_no_plan_intent_switching_sequences_emits_sequence_changed() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let revision = hello_revision(&mut serve);
    let added = call(
        &mut serve,
        2,
        "sequence.add",
        Some(json!({"base_revision": revision, "name": "Target"})),
    );
    let after_add = added["result"]["revision"].as_u64().expect("revision");
    let target = added["result"]["sequence"]["id"].as_u64().expect("id") as u32;
    assert_eq!(serve.read()["method"], "project.changed");
    assert_eq!(serve.read()["method"], "sequence.changed");

    let proposed = call(
        &mut serve,
        3,
        "intent.propose",
        Some(json!({
            "expert": "clip",
            "expert_version": "0.1",
            "sequence": target,
            "title": "Switch target",
            "base_revision": after_add
        })),
    );
    let id = proposed["result"]["id"].as_u64().expect("intent id");
    let applied = call(
        &mut serve,
        4,
        "intent.apply",
        Some(json!({"id": id, "base_revision": after_add})),
    );
    assert_eq!(applied["result"]["changed"], true, "{applied}");
    assert_eq!(serve.read()["method"], "project.changed");
    let event = serve.read();
    assert_eq!(event["method"], "sequence.changed");
    assert_eq!(event["params"]["active"], target);
    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn intent_preview_with_unflattenable_nested_expectation_does_not_panic() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut project = nle_core::Project::load(&sandbox.file(P)).expect("load base");
    let s = nle_core::Seconds::from_integer;
    let video = project.video.clone();
    let child = project
        .add_sequence("Mismatch", Some(s(24)), video)
        .expect("child");
    project.sequence_mut(child).unwrap().timeline.tracks = project.timeline.tracks.clone();
    let sequence = nle_core::timeline::NestedSequence::new(10, child, s(0), s(6));
    let nested = nle_core::timeline::Segment::Sequence(sequence);
    let track = project.timeline.video_track_mut().unwrap();
    track.segments.push(nested);
    project
        .save(&sandbox.file(P))
        .expect("save unflattenable project");
    let mut serve = sandbox.serve();
    let revision = hello_revision(&mut serve);
    let id = propose(&mut serve, 2, revision);
    let preview = call(&mut serve, 3, "intent.preview", Some(json!({"id": id})));
    assert_eq!(preview["error"]["code"], -32602, "{preview}");
    let message = preview["error"]["message"].as_str().unwrap();
    assert!(
        message.contains(&format!("nested sequence #{child}")) && message.contains("fps"),
        "{message}"
    );
    let alive = call(&mut serve, 4, "hello", None);
    assert_eq!(alive["result"]["revision"], revision);
}
