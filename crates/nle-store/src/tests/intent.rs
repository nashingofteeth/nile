use super::*;
use serde_json::Value;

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

#[test]
fn approval_policy_round_trips_or_defaults_when_absent() {
    let dir = project();
    let path = dir.path().join("nile.json");
    assert_eq!(
        ApprovalPolicy::load(&path).unwrap(),
        ApprovalPolicy::default()
    );
    let policy = ApprovalPolicy {
        policies: vec![PolicyEntry {
            id: "nightly".into(),
            expert: "course".into(),
            reason: "read-only".into(),
            created_by: Actor::Human,
            created_at: 1,
        }],
        ..ApprovalPolicy::default()
    };
    policy.save(&path).unwrap();
    assert_eq!(ApprovalPolicy::load(&path).unwrap(), policy);
}
