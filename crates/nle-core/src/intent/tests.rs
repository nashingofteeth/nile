use serde_json::Value;

use crate::action::Action;
use crate::annotation::Anchor;
use crate::expect::Expectation;
use crate::provenance::Actor;
use crate::time::Seconds;

use super::*;

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("nile.json"), b"{}").unwrap();
    dir
}

fn proposed() -> Intent {
    Intent::proposed(
        "clip".into(),
        "0.1".into(),
        Actor::Agent("clip/0.1".into()),
        1,
        "Cut the opener".into(),
        7,
    )
}

#[test]
fn store_assigns_monotonic_ids_and_round_trips() {
    let dir = project();
    let store = IntentStore::at(&dir.path().join("nile.json"));
    let first = store.create(proposed()).unwrap();
    let second = store.create(proposed()).unwrap();
    assert_eq!((first.id, second.id), (1, 2));
    assert_eq!(store.get(1).unwrap().title, "Cut the opener");
    assert_eq!(store.get(2).unwrap().id, 2);
    assert_eq!(store.list().unwrap().len(), 2);
}

#[test]
fn payload_and_action_limits_are_refused() {
    let dir = project();
    let store = IntentStore::at(&dir.path().join("nile.json"));
    let mut intent = proposed();
    intent.payload = Value::String("x".repeat(MAX_PAYLOAD_BYTES + 1));
    assert!(store.create(intent).is_err());

    let mut intent = proposed();
    intent.actions = vec![Action::Undo; MAX_ACTIONS + 1];
    assert!(store.create(intent).is_err());
}

#[test]
fn proposed_intent_applies_directly_and_approve_stays_human_only() {
    let mut intent = proposed();
    assert!(!intent.approval.required, "post-review default");
    assert!(intent.may_apply(), "proposed applies directly");
    assert!(intent.approve(&Actor::Agent("clip/0.1".into())).is_err());
    intent.mark_applied().unwrap();
    assert_eq!(intent.state, IntentState::Applied);
}

#[test]
fn skip_requires_the_policy_to_match() {
    let policy = ApprovalPolicy {
        policies: vec![PolicyEntry {
            id: "nightly".into(),
            expert: "course".into(),
            reason: "read-only".into(),
            created_by: Actor::Human,
            created_at: 0,
        }],
        ..ApprovalPolicy::default()
    };
    let mut intent = proposed();
    intent.expert = "course".into();
    // Agent can never skip.
    assert!(
        intent
            .skip(
                &Actor::Agent("course/0.1".into()),
                &policy,
                None,
                "trust me"
            )
            .is_err()
    );
    // A policy id must exist and match the expert.
    assert!(
        intent
            .skip(&Actor::Policy("nightly".into()), &policy, None, "night")
            .is_ok()
    );
    let mut other = proposed();
    other.expert = "clip".into();
    assert!(
        other
            .skip(&Actor::Policy("nightly".into()), &policy, None, "night")
            .is_err()
    );
    // A human may skip.
    let mut human = proposed();
    human
        .skip(&Actor::Human, &policy, None, "reviewed")
        .unwrap();
    assert!(human.may_apply());
}

#[test]
fn expectations_must_be_timeline_anchored() {
    let mut intent = proposed();
    intent.expectations = vec![IntentExpectation {
        anchor: Anchor::Source {
            source: crate::annotation::SourceRef::Asset { id: 1 },
            time: Seconds::from_integer(0),
        },
        expect: Expectation::NoSliver {
            min_frames: 1,
            asset: None,
        },
    }];
    assert!(intent.validate().is_err());
    intent.expectations.clear();
    intent.alternate = Some(IntentWork {
        sequence_plan: None,
        sequence: 1,
        actions: Vec::new(),
        expectations: vec![IntentExpectation {
            anchor: Anchor::Source {
                source: crate::annotation::SourceRef::Asset { id: 1 },
                time: Seconds::from_integer(0),
            },
            expect: Expectation::NoSliver {
                min_frames: 1,
                asset: None,
            },
        }],
        scope: IntentScope::default(),
        payload: serde_json::Value::Null,
    });
    assert!(
        intent.validate().is_err(),
        "the alternate's expectations are validated too"
    );
}

#[test]
fn artifact_paths_cannot_escape() {
    let mut intent = proposed();
    intent.artifacts = vec![ArtifactRef {
        name: "report".into(),
        path: "../outside.json".into(),
        bytes: 1,
        hash: "0".into(),
    }];
    assert!(intent.validate().is_err());
}
