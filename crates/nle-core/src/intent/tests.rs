use serde_json::Value;

use crate::action::Action;
use crate::annotation::Anchor;
use crate::expect::Expectation;
use crate::provenance::Actor;
use crate::time::Seconds;

use super::*;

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
fn payload_and_action_limits_are_refused() {
    let mut intent = proposed();
    intent.payload = Value::String("x".repeat(MAX_PAYLOAD_BYTES + 1));
    assert!(intent.validate().is_err());

    let mut intent = proposed();
    intent.actions = vec![Action::Undo; MAX_ACTIONS + 1];
    assert!(intent.validate().is_err());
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
fn human_skip_with_an_unconfigured_policy_is_refused() {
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

    let error = intent
        .skip(&Actor::Human, &policy, Some("missing"), "reviewed")
        .expect_err("an unknown policy id must not be recorded");
    assert!(matches!(error, IntentError::Invalid(_)), "{error:?}");
    assert_eq!(intent.state, IntentState::Proposed);
    assert!(intent.approval.policy.is_none());

    let error = intent
        .skip(&Actor::Human, &policy, Some("nightly"), "reviewed")
        .expect_err("a policy for another expert must not be recorded");
    assert!(error.to_string().contains("nightly"), "{error}");
    assert_eq!(intent.state, IntentState::Proposed);
    assert!(intent.approval.policy.is_none());

    let mut matching = proposed();
    matching.expert = "course".into();
    matching
        .skip(&Actor::Human, &policy, Some("nightly"), "reviewed")
        .unwrap();
    assert_eq!(matching.approval.policy.as_deref(), Some("nightly"));
    assert_eq!(matching.approval.by, Actor::Human);

    let mut plain = proposed();
    plain
        .skip(&Actor::Human, &policy, None, "reviewed")
        .unwrap();
    assert!(plain.approval.policy.is_none());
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

#[test]
fn alternate_work_caps_and_absolute_artifacts_are_refused() {
    let mut intent = proposed();
    intent.alternate = Some(IntentWork {
        sequence_plan: None,
        sequence: 1,
        actions: vec![Action::Undo; MAX_ACTIONS + 1],
        expectations: Vec::new(),
        scope: IntentScope::default(),
        payload: serde_json::Value::Null,
    });
    assert!(intent.validate().is_err(), "alternate action cap");

    let mut intent = proposed();
    intent.alternate = Some(IntentWork {
        sequence_plan: None,
        sequence: 1,
        actions: Vec::new(),
        expectations: Vec::new(),
        scope: IntentScope::default(),
        payload: Value::String("x".repeat(MAX_PAYLOAD_BYTES + 1)),
    });
    assert!(intent.validate().is_err(), "alternate payload cap");

    let mut intent = proposed();
    intent.artifacts = vec![ArtifactRef {
        name: "report".into(),
        path: "/etc/passwd".into(),
        bytes: 1,
        hash: "0".into(),
    }];
    assert!(intent.validate().is_err(), "absolute artifact path");
}

#[test]
fn reject_refuses_terminal_states() {
    for state in [
        IntentState::Draft,
        IntentState::Applied,
        IntentState::Rejected,
        IntentState::Superseded,
    ] {
        let mut intent = proposed();
        intent.state = state;
        assert!(
            intent.reject(&Actor::Human, "no").is_err(),
            "{state:?} must not transition to rejected"
        );
        assert_eq!(intent.state, state, "state stays untouched");
    }
    for state in [IntentState::Proposed, IntentState::Approved] {
        let mut intent = proposed();
        intent.state = state;
        intent.reject(&Actor::Human, "no").unwrap();
        assert_eq!(intent.state, IntentState::Rejected);
    }
}
