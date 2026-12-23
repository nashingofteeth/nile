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

#[test]
fn store_paths_and_ids_never_recycle() {
    let dir = project();
    let path = dir.path().join("nile.json");
    let store = IntentStore::at(&path);
    let first = store.create(proposed()).unwrap();
    assert_eq!(store.dir(), crate::state::state_dir(&path).join("intents"));
    assert!(store.dir().join(format!("{}.json", first.id)).is_file());
    std::fs::remove_file(store.dir().join("1.json")).unwrap();
    let second = store.create(proposed()).unwrap();
    assert_eq!(second.id, 2, "deleted ids are not recycled");
    assert_eq!(
        std::fs::read_to_string(store.dir().join(".next-id")).unwrap(),
        "3"
    );
    let reopened = IntentStore::at(&path);
    let third = reopened.create(proposed()).unwrap();
    assert_eq!(third.id, 3, "reopening reads the .next-id high-water");
}

#[test]
fn corrupt_or_low_id_counters_refuse_or_never_recycle() {
    let dir = project();
    let path = dir.path().join("nile.json");
    let store = IntentStore::at(&path);
    let first = store.create(proposed()).unwrap();
    let original = std::fs::read(store.dir().join(format!("{}.json", first.id))).unwrap();
    std::fs::write(store.dir().join(".next-id"), "not-a-number").unwrap();
    assert!(
        store.create(proposed()).is_err(),
        "a corrupt counter is refused, not reset to overwrite #1"
    );
    assert_eq!(
        std::fs::read(store.dir().join(format!("{}.json", first.id))).unwrap(),
        original
    );
    std::fs::write(store.dir().join(".next-id"), "1").unwrap();
    let second = store.create(proposed()).unwrap();
    assert_eq!(second.id, 2, "a stale low counter still skips existing ids");
    assert_eq!(
        std::fs::read(store.dir().join(format!("{}.json", first.id))).unwrap(),
        original
    );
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
fn get_refuses_a_hand_edited_invalid_intent() {
    let dir = project();
    let path = dir.path().join("nile.json");
    let store = IntentStore::at(&path);
    let created = store.create(proposed()).unwrap();
    let file = store.dir().join(format!("{}.json", created.id));
    let mut value: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    value["version"] = Value::from(99);
    std::fs::write(&file, serde_json::to_vec(&value).unwrap()).unwrap();
    assert!(
        store.get(created.id).is_err(),
        "a future-version intent is refused on load"
    );
}

#[test]
fn annotate_is_human_only_and_persists_a_review_note() {
    let dir = project();
    let store = IntentStore::at(&dir.path().join("nile.json"));
    let intent = store.create(proposed()).unwrap();
    let id = intent.id;
    let empty = serde_json::to_value(&intent).unwrap();
    assert!(
        empty.get("review_note").is_none(),
        "an empty note keeps the old JSON shape"
    );

    let mut stored = store.get(id).unwrap();
    assert!(
        stored
            .annotate(&Actor::Agent("clip/0.1".into()), "nope")
            .is_err()
    );
    stored
        .annotate(&Actor::Human, "  tighten the opening  ")
        .unwrap();
    store.save(&stored).unwrap();
    assert_eq!(store.get(id).unwrap().review_note, "tighten the opening");

    let mut huge = store.get(id).unwrap();
    let error = huge
        .annotate(&Actor::Human, &"x".repeat(MAX_REVIEW_NOTE_BYTES + 1))
        .unwrap_err();
    assert!(error.to_string().contains("review note"), "{error}");

    let mut cleared = store.get(id).unwrap();
    cleared.annotate(&Actor::Human, "   ").unwrap();
    store.save(&cleared).unwrap();
    assert_eq!(store.get(id).unwrap().review_note, "");
    let cleared_json = serde_json::to_value(store.get(id).unwrap()).unwrap();
    assert!(cleared_json.get("review_note").is_none());
}
