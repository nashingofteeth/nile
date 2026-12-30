//! Intent call shapes and the typed intent client.

mod common;

use std::io::Cursor;

use common::{Fake, exchange, sample_intent};
use nle_core::{Action, Actor, IntentScope, IntentSequence, IntentWork, Seconds};
use nle_protocol::{Call, Client, IntentWorkSummary, Outcome, Preview, Reply};
use serde_json::json;

/// The intent catalog is additive: propose carries the typed plan/actions/
/// expectations, lifecycle calls carry an id, and apply returns the applied
/// intent plus the normal outcome.
#[test]
fn intent_calls_round_trip_and_apply_returns_the_outcome() {
    let call = Call::IntentPropose {
        expert: "clip".into(),
        expert_version: "0.1".into(),
        sequence: 0,
        title: "Cut the opener".into(),
        brief: "keep the best take".into(),
        scope: IntentScope::default(),
        sequence_plan: Some(IntentSequence::Create {
            name: "Vertical".into(),
            fps: Some(Seconds::from_integer(30)),
            video: None,
            canvas: None,
            fit: None,
            preset: None,
            audio_source: None,
        }),
        payload: json!({"candidate": 2}),
        actions: vec![Action::Split { track: 0, at: 1.0 }],
        expectations: Vec::new(),
        alternate: None,
        artifacts: Vec::new(),
        base_revision: 7,
    };
    let params = call.params().expect("params");
    assert_eq!(params["expert"], "clip");
    assert_eq!(params["sequence_plan"]["kind"], "create");
    assert_eq!(params["actions"][0]["action"], "split");
    assert_eq!(params["base_revision"], 7);
    assert_eq!(Call::decode(call.method(), params).expect("decode"), call);

    let (reply, _) = exchange(&mut Fake::new(7), call);
    let Reply::Intent(intent) = reply.expect("propose") else {
        panic!("expected an intent");
    };
    assert_eq!(intent.state, nle_core::IntentState::Proposed);

    // An agent may propose but never approve or skip.
    let agent = Call::IntentApprove {
        id: 1,
        by: Actor::Agent("clip/0.1".into()),
    };
    let (reply, _) = exchange(&mut Fake::new(7), agent);
    assert!(reply.is_err(), "an agent must not approve");

    let (reply, _) = exchange(
        &mut Fake::new(7),
        Call::IntentApprove {
            id: 1,
            by: Actor::Human,
        },
    );
    let Reply::Intent(intent) = reply.expect("approve") else {
        panic!("expected an intent");
    };
    assert_eq!(intent.state, nle_core::IntentState::Approved);

    let (reply, _) = exchange(&mut Fake::new(7), Call::IntentPreview { id: 1 });
    assert!(matches!(reply, Ok(Reply::Preview(ref preview)) if preview.outcome.changed));

    let (reply, _) = exchange(
        &mut Fake::new(7),
        Call::IntentApply {
            id: 1,
            base_revision: 7,
        },
    );
    let Reply::IntentApply(applied) = reply.expect("apply") else {
        panic!("expected an intent apply");
    };
    assert_eq!(applied.intent.state, nle_core::IntentState::Applied);
    assert_eq!(applied.outcome.revision, 8);
}

#[test]
fn the_intent_client_decodes_a_summary_list() {
    let summary = nle_protocol::IntentSummary::from(&sample_intent(3));
    let result = json!({"intents": [summary]});
    let input = format!("{}\n", json!({"jsonrpc": "2.0", "id": 1, "result": result}));
    let mut client = Client::new(Cursor::new(input), Vec::new());
    let list = client.intents(Some(1)).expect("intent list");
    assert_eq!(list.intents.len(), 1);
    assert_eq!(list.intents[0].id, 3);
    assert_eq!(list.intents[0].expert, "clip");
    assert_eq!(list.intents[0].actions, 0);
}

#[test]
fn the_summary_reports_the_alternate_counts_without_changing_old_json() {
    let mut intent = sample_intent(3);
    intent.alternate = Some(IntentWork {
        sequence_plan: None,
        sequence: 2,
        actions: vec![Action::Undo],
        expectations: Vec::new(),
        scope: IntentScope::default(),
        payload: json!({"aspect": "16x9"}),
    });
    let summary = nle_protocol::IntentSummary::from(&intent);
    assert_eq!(
        summary.alternate,
        Some(IntentWorkSummary {
            sequence: 2,
            sequence_plan: false,
            actions: 1,
            expectations: 0,
        })
    );

    // The alternate block round-trips, and an intent without alternate work
    // keeps the old JSON shape.
    let with_alternate = serde_json::to_value(&summary).expect("summary json");
    assert_eq!(with_alternate["alternate"]["sequence"], 2);
    assert_eq!(with_alternate["alternate"]["actions"], 1);
    let decoded: nle_protocol::IntentSummary =
        serde_json::from_value(with_alternate).expect("alternate summary");
    assert_eq!(decoded.alternate, summary.alternate);

    let plain = serde_json::to_value(nle_protocol::IntentSummary::from(&sample_intent(3)))
        .expect("summary json");
    assert!(
        plain.get("alternate").is_none(),
        "the alternate field is omitted when absent"
    );
    let decoded: nle_protocol::IntentSummary =
        serde_json::from_value(plain).expect("older summary");
    assert_eq!(decoded.alternate, None);
}

#[test]
fn preview_evidence_is_additive_and_keeps_action_preview_unchanged() {
    let evidence: nle_core::EvidenceBundle = serde_json::from_value(json!({
        "provenance": {
            "intent": 4,
            "expert": "clip",
            "expert_version": "0.1",
            "actor": {"Agent": "clip/0.1"},
            "base_revision": 7,
            "created": 123
        },
        "diff": {
            "sequences": [{
                "sequence": 1,
                "settings_changed": false,
                "before_duration": "4/1",
                "after_duration": "2/1",
                "duration_delta": "-2/1",
                "tracks": [{
                    "track": 0,
                    "before_segments": 2,
                    "after_segments": 2,
                    "segments_changed": true,
                    "kind_changed": false,
                    "muted_changed": false,
                    "sync_changed": false,
                    "added_clips": [4],
                    "removed_clips": [2],
                    "changed_clips": [1]
                }]
            }],
            "playhead": {
                "sequence_before": 1,
                "sequence_after": 1,
                "before": "1/1",
                "anchor": {"on": "clip", "clip": 1, "source": "0/1"},
                "after": "1/1",
                "moved": false
            }
        },
        "expectations": [{
            "sequence": 1,
            "id": 9,
            "check": "cam",
            "status": "open",
            "result": "pass"
        }],
        "refs": {
            "stills": [{"sequence": 1, "at": "1/2", "frame": 15, "clip": 1}],
            "contact_sheet": {
                "sequence": 1,
                "start": "1/2",
                "end": "3/2",
                "columns": 3,
                "timestamps": true
            },
            "audio_summary": [{
                "sequence": 1,
                "before": {
                    "duration": "4/1",
                    "has_audio": true,
                    "audio_source": "mix",
                    "normalize": false,
                    "fade_in": "0/1",
                    "fade_out": "0/1",
                    "audio_tracks": 1,
                    "audio_clips": 1
                },
                "after": {
                    "duration": "2/1",
                    "has_audio": true,
                    "audio_source": "mix",
                    "normalize": false,
                    "fade_in": "0/1",
                    "fade_out": "0/1",
                    "audio_tracks": 1,
                    "audio_clips": 1
                }
            }],
            "reports": [{
                "sequence": 1,
                "revision": 7,
                "frame_count": 60,
                "expectations": 1
            }]
        }
    }))
    .expect("typed evidence sample");

    let outcome = Outcome {
        revision: 7,
        depth: 0,
        desc: "preview intent #1".into(),
        changed: true,
        ..Outcome::default()
    };
    let preview = Preview {
        outcome: outcome.clone(),
        evidence: Some(evidence.clone()),
    };
    let value = serde_json::to_value(&preview).expect("preview json");
    assert_eq!(value["changed"], true, "the outcome stays flattened");
    assert_eq!(
        value["evidence"]["provenance"]["actor"]["Agent"],
        "clip/0.1"
    );
    assert_eq!(
        value["evidence"]["diff"]["sequences"][0]["duration_delta"],
        "-2/1"
    );
    assert_eq!(
        value["evidence"]["diff"]["playhead"]["anchor"]["on"],
        "clip"
    );
    assert_eq!(value["evidence"]["expectations"][0]["result"], "pass");
    let decoded: Preview = serde_json::from_value(value).expect("preview decode");
    assert_eq!(decoded, preview);

    // Action previews and replies from older servers have no evidence key.
    let action = Preview {
        outcome,
        evidence: None,
    };
    let value = serde_json::to_value(&action).expect("action preview json");
    assert!(value.get("evidence").is_none(), "{value}");
    let legacy: Preview = serde_json::from_value(json!({
        "revision": 7,
        "depth": 0,
        "desc": "split",
        "changed": true
    }))
    .expect("legacy preview decode");
    assert_eq!(legacy.evidence, None);
}

#[test]
fn annotate_round_trips_and_refuses_agents() {
    let call = Call::IntentAnnotate {
        id: 1,
        by: Actor::Human,
        note: "tighten the opening".into(),
    };
    let params = call.params().expect("params");
    assert_eq!(params["note"], "tighten the opening");
    assert_eq!(Call::decode(call.method(), params).expect("decode"), call);
    let (reply, _) = exchange(&mut Fake::new(7), call);
    let Reply::Intent(intent) = reply.expect("annotate") else {
        panic!("expected an intent");
    };
    assert_eq!(intent.review_note, "tighten the opening");

    let agent = Call::IntentAnnotate {
        id: 1,
        by: Actor::Agent("clip/0.1".into()),
        note: "trust me".into(),
    };
    let (reply, _) = exchange(&mut Fake::new(7), agent);
    assert!(reply.is_err(), "an agent must not annotate");
}

#[test]
fn intent_wire_docs_do_not_require_prior_approval() {
    for (name, text) in [
        ("call/mod.rs", include_str!("../src/call/mod.rs")),
        ("intent_client.rs", include_str!("../src/intent_client.rs")),
        ("rpc.rs", include_str!("../src/rpc.rs")),
        (
            "intent_summary.rs",
            include_str!("../src/intent_summary.rs"),
        ),
        (
            "core intent mod",
            include_str!("../../nle-core/src/intent/mod.rs"),
        ),
        (
            "core intent model",
            include_str!("../../nle-core/src/intent/model.rs"),
        ),
        (
            "cli intent",
            include_str!("../../nle-cli/src/cli/intent.rs"),
        ),
    ] {
        let lower = text.to_ascii_lowercase();
        for needle in [
            "for human approval",
            "apply an approved/skipped intent",
            "re-propose and re-approve",
            "human approves",
            "waiting for approval",
            "requires approval by default",
            "requires approval/skip before apply",
            "approved batch",
        ] {
            assert!(
                !lower.contains(needle),
                "{name} still requires approval: {needle}"
            );
        }
    }
}
