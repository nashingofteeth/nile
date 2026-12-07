//! Intent call shapes and the typed intent client.

mod common;

use std::io::Cursor;

use common::{Fake, exchange, sample_intent};
use nle_core::{Action, Actor, IntentScope, IntentSequence, IntentWork, Seconds};
use nle_protocol::{Call, Client, IntentWorkSummary, Reply};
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
