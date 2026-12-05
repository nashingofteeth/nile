use super::*;
use crate::classify::Evidence;
use crate::excerpts::Hit;
use crate::miner::FixtureMiner;
use crate::outline::catalog;
use crate::verdicts::StepStatus;

fn evidence() -> BTreeMap<String, Evidence> {
    BTreeMap::from([(
        "skills.template".to_string(),
        Evidence {
            hits: vec![Hit {
                shoot: "s1".into(),
                start: 100.0,
                end: Some(110.0),
                kind: Some("demo".into()),
                confidence: Some(0.9),
                quote: Some("cut the template and iron the freezer paper".into()),
                ..Hit::default()
            }],
            ..Evidence::default()
        },
    )])
}

fn segments() -> BTreeMap<String, Vec<TranscriptLine>> {
    BTreeMap::from([(
        "s1".to_string(),
        vec![TranscriptLine {
            start: 100.0,
            end: 110.0,
            text: "Cut the template, clip it, then iron the freezer paper.".into(),
        }],
    )])
}

fn options(cache: &std::path::Path) -> StepOptions {
    StepOptions {
        cache: cache.to_path_buf(),
        no_cache: false,
        dry_run: false,
        model: Some("test/model".into()),
        max_chars: 24_000,
        selected: None,
    }
}

fn fixture(dir: &std::path::Path, chunks: &str) -> std::path::PathBuf {
    let path = dir.join("steps.json");
    std::fs::write(&path, format!(r#"{{"chunks":{chunks}}}"#)).expect("fixture");
    path
}

fn fixture_at(
    dir: &std::path::Path,
    index: usize,
    answer: serde_json::Value,
) -> std::path::PathBuf {
    let path = dir.join("steps.json");
    let mut chunks = vec![serde_json::json!({"answer": {"steps": []}}); 16];
    chunks[index] = serde_json::json!({ "answer": answer });
    std::fs::write(&path, serde_json::json!({ "chunks": chunks }).to_string()).expect("fixture");
    path
}

#[test]
fn grounded_verdicts_are_cached_per_item() {
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = dir.path().join("cache");
    let path = fixture_at(
        dir.path(),
        15,
        serde_json::json!({"steps": [
            {"step": "cut", "status": "shown", "shoot": "s1", "start": 100, "quote": "cut the template"},
            {"step": "clips", "status": "shown", "shoot": "s1", "start": 100, "quote": "clip it"},
            {"step": "freezer", "status": "shown", "shoot": "s1", "start": 100, "quote": "iron the freezer paper"}
        ]}),
    );
    let mut miner = FixtureMiner::load(&path).expect("miner");
    let first = run_steps(
        &catalog(),
        &evidence(),
        &segments(),
        &options(&cache),
        &mut miner,
    )
    .expect("first");
    assert_eq!(first.prompts, 1);
    assert_eq!(first.cached, 0);
    assert!(first.errors.is_empty());
    let verdicts = &first.verdicts["skills.template"];
    assert_eq!(verdicts.len(), 3);
    assert!(verdicts.iter().all(|verdict| !verdict.ungrounded));

    std::fs::write(&path, r#"{"chunks":[]}"#).expect("empty");
    let mut second_miner = FixtureMiner::load(&path).expect("miner");
    let second = run_steps(
        &catalog(),
        &evidence(),
        &segments(),
        &options(&cache),
        &mut second_miner,
    )
    .expect("second");
    assert_eq!(second.cached, 1);
    assert_eq!(second_miner.calls(), 0);
    assert_eq!(second.verdicts, first.verdicts);
}

#[test]
fn dry_run_sizes_without_a_call() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = fixture(dir.path(), "[]");
    let mut miner = FixtureMiner::load(&path).expect("miner");
    let mut options = options(&dir.path().join("cache"));
    options.dry_run = true;
    let outcome =
        run_steps(&catalog(), &evidence(), &segments(), &options, &mut miner).expect("dry");
    assert!(outcome.dry_run);
    assert_eq!(outcome.prompts, 1);
    assert!(outcome.chars > 0);
    assert_eq!(miner.calls(), 0);
}

#[test]
fn a_failed_item_is_visible_and_others_still_run() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = fixture(dir.path(), "[]");
    let mut miner = FixtureMiner::load(&path).expect("miner");
    let outcome = run_steps(
        &catalog(),
        &evidence(),
        &segments(),
        &options(&dir.path().join("cache")),
        &mut miner,
    )
    .expect("steps");
    assert_eq!(outcome.errors.len(), 1);
    assert_eq!(outcome.errors[0].item, "skills.template");
    assert!(!outcome.verdicts.contains_key("skills.template"));
}

#[test]
fn items_without_excerpts_are_judged_absent() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = fixture(dir.path(), "[]");
    let mut miner = FixtureMiner::load(&path).expect("miner");
    let outcome = run_steps(
        &catalog(),
        &BTreeMap::new(),
        &BTreeMap::new(),
        &options(&dir.path().join("cache")),
        &mut miner,
    )
    .expect("steps");
    assert_eq!(outcome.prompts, 0);
    assert_eq!(miner.calls(), 0);
    let verdicts = &outcome.verdicts["skills.template"];
    assert_eq!(verdicts.len(), 3);
    assert!(
        verdicts
            .iter()
            .all(|verdict| verdict.status == StepStatus::Absent)
    );
}

#[test]
fn a_malformed_step_answer_is_an_item_error() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = fixture_at(dir.path(), 15, serde_json::json!({"hits": []}));
    let mut miner = FixtureMiner::load(&path).expect("miner");
    let outcome = run_steps(
        &catalog(),
        &evidence(),
        &segments(),
        &options(&dir.path().join("cache")),
        &mut miner,
    )
    .expect("steps");
    assert_eq!(outcome.errors.len(), 1);
    assert!(outcome.errors[0].error.contains("no steps array"));
}

fn two_item_evidence() -> BTreeMap<String, Evidence> {
    BTreeMap::from([
        (
            "tools.felt-types".into(),
            Evidence {
                hits: vec![Hit {
                    shoot: "s1".into(),
                    start: 100.0,
                    end: Some(110.0),
                    kind: Some("demo".into()),
                    confidence: Some(0.9),
                    quote: Some("100% wool felt".into()),
                    ..Hit::default()
                }],
                ..Evidence::default()
            },
        ),
        (
            "tools.floss".into(),
            Evidence {
                hits: vec![Hit {
                    shoot: "s1".into(),
                    start: 200.0,
                    end: Some(210.0),
                    kind: Some("demo".into()),
                    confidence: Some(0.9),
                    quote: Some("DMC floss skein".into()),
                    ..Hit::default()
                }],
                ..Evidence::default()
            },
        ),
    ])
}

fn two_item_segments() -> BTreeMap<String, Vec<TranscriptLine>> {
    BTreeMap::from([(
        "s1".to_string(),
        vec![
            TranscriptLine {
                start: 100.0,
                end: 110.0,
                text: "This is 100% wool felt.".into(),
            },
            TranscriptLine {
                start: 200.0,
                end: 210.0,
                text: "Here is a DMC floss skein.".into(),
            },
        ],
    )])
}

#[test]
fn a_cached_item_does_not_shift_the_next_fixture_index() {
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = dir.path().join("cache");
    let path = dir.path().join("steps.json");
    let mut chunks = vec![serde_json::json!({"answer": {"steps": []}}); 16];
    chunks[0] = serde_json::json!({"answer": {"steps": [
        {"step": "compare", "status": "shown", "shoot": "s1", "start": 100, "quote": "100% wool felt"}
    ]}});
    chunks[1] = serde_json::json!({"answer": {"steps": [
        {"step": "dmc", "status": "shown", "shoot": "s1", "start": 200, "quote": "DMC floss skein"}
    ]}});
    std::fs::write(&path, serde_json::json!({"chunks": chunks}).to_string()).expect("fixture");

    let mut first = FixtureMiner::load(&path).expect("miner");
    let one = run_steps(
        &catalog(),
        &two_item_evidence(),
        &two_item_segments(),
        &options(&cache),
        &mut first,
    )
    .expect("first");
    assert_eq!(one.verdicts["tools.floss"][0].status, StepStatus::Shown);

    let floss_cache = cache.join("tools_floss");
    std::fs::remove_dir_all(&floss_cache).expect("remove floss cache");
    let mut second = FixtureMiner::load(&path).expect("miner");
    let two = run_steps(
        &catalog(),
        &two_item_evidence(),
        &two_item_segments(),
        &options(&cache),
        &mut second,
    )
    .expect("second");
    assert_eq!(two.cached, 1);
    assert_eq!(two.verdicts["tools.floss"][0].status, StepStatus::Shown);
    assert_eq!(two.verdicts["tools.floss"][0].step, "dmc");
}

#[cfg(unix)]
#[test]
fn the_live_step_miner_parses_ndjson_verdicts() {
    use crate::miner::OpencodeMiner;
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    let dir = tempfile::tempdir().expect("temp dir");
    let bin = dir.path().join("opencode.sh");
    std::fs::write(
        &bin,
        "#!/bin/sh\n\
         [ \"$1\" = run ] || exit 3\n\
         [ \"$8\" = --agent ] && [ \"$9\" = general ] || exit 4\n\
         printf '%s\\n' '{\"type\":\"text\",\"part\":{\"text\":\"{\\\"steps\\\":[{\\\"step\\\":\\\"cut\\\",\\\"status\\\":\\\"shown\\\",\\\"shoot\\\":\\\"s1\\\",\\\"start\\\":100,\\\"quote\\\":\\\"cut the template\\\"},{\\\"step\\\":\\\"clips\\\",\\\"status\\\":\\\"shown\\\",\\\"shoot\\\":\\\"s1\\\",\\\"start\\\":100,\\\"quote\\\":\\\"clip it\\\"},{\\\"step\\\":\\\"freezer\\\",\\\"status\\\":\\\"shown\\\",\\\"shoot\\\":\\\"s1\\\",\\\"start\\\":100,\\\"quote\\\":\\\"iron the freezer paper\\\"}]}\"}}'\n",
    )
    .expect("script");
    let mut permissions = std::fs::metadata(&bin).expect("stat").permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&bin, permissions).expect("chmod");

    let cache = dir.path().join("cache");
    let mut miner = OpencodeMiner::new(Some("test/model".into()), Duration::from_secs(10));
    miner.bin = bin;
    let outcome = run_steps(
        &catalog(),
        &evidence(),
        &segments(),
        &options(&cache),
        &mut miner,
    )
    .expect("steps");
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(outcome.verdicts["skills.template"].len(), 3);
    assert!(
        outcome.verdicts["skills.template"]
            .iter()
            .all(|verdict| !verdict.ungrounded)
    );
}
