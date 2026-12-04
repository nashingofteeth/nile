use super::*;
use crate::classify::Evidence;
use crate::excerpts::Hit;
use crate::miner::FixtureMiner;
use crate::outline::catalog;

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
    }
}

fn fixture(dir: &std::path::Path, chunks: &str) -> std::path::PathBuf {
    let path = dir.join("steps.json");
    std::fs::write(&path, format!(r#"{{"chunks":{chunks}}}"#)).expect("fixture");
    path
}

#[test]
fn grounded_verdicts_are_cached_per_item() {
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = dir.path().join("cache");
    let path = fixture(
        dir.path(),
        r#"[{"answer":{"steps":[
            {"step":"cut","status":"shown","shoot":"s1","start":100,"quote":"cut the template"},
            {"step":"clips","status":"shown","shoot":"s1","start":100,"quote":"clip it"},
            {"step":"freezer","status":"shown","shoot":"s1","start":100,"quote":"iron the freezer paper"}
        ]}}]"#,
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
    assert!(outcome.verdicts.is_empty());
}

#[test]
fn items_without_excerpts_are_skipped() {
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
}

#[test]
fn a_malformed_step_answer_is_an_item_error() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = fixture(dir.path(), r#"[{"answer":{"hits":[]}}]"#);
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
