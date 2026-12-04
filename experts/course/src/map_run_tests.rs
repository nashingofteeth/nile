use super::*;
use crate::miner::FixtureMiner;
use crate::outline::catalog;

fn transcript() -> Vec<TranscriptLine> {
    vec![
        TranscriptLine {
            start: 0.0,
            end: 10.0,
            text: "This is 100% wool felt.".into(),
        },
        TranscriptLine {
            start: 10.0,
            end: 20.0,
            text: "It does not fray when cut.".into(),
        },
    ]
}

fn options(cache: &Path) -> MapOptions {
    MapOptions {
        shoot: "s1".into(),
        duration: Some(600.0),
        max_chars: 9_000,
        overlap: 2,
        cap: 8,
        signal_cap: 300,
        cache: cache.to_path_buf(),
        no_cache: false,
        dry_run: false,
        model: Some("test/model".into()),
    }
}

fn fixture(dir: &Path, chunks: &str) -> std::path::PathBuf {
    let path = dir.join("fixture.json");
    std::fs::write(&path, format!(r#"{{"chunks":{chunks}}}"#)).expect("fixture");
    path
}

#[test]
fn one_answer_is_sanitized_merged_and_cached() {
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = dir.path().join("cache");
    let path = fixture(
        dir.path(),
        r#"[{"answer":{"hits":[{"item":"tools.felt-types","start":0,"end":10,"quote":"100% wool felt","kind":"demo","confidence":0.9}],"signals":[]}}]"#,
    );
    let mut miner = FixtureMiner::load(&path).expect("miner");
    let first =
        run_map(&catalog(), &transcript(), &options(&cache), &mut miner).expect("first map");
    assert_eq!(first.chunks, 1);
    assert_eq!(first.cached, 0);
    assert!(first.errors.is_empty());
    assert_eq!(first.hits["tools.felt-types"].len(), 1);
    assert_eq!(first.hits["tools.felt-types"][0].chunk, Some(0));
    assert!(cache.join("s1").is_dir());

    let mut second_miner = FixtureMiner::load(&path).expect("miner");
    let second = run_map(
        &catalog(),
        &transcript(),
        &options(&cache),
        &mut second_miner,
    )
    .expect("second map");
    assert_eq!(second.cached, 1);
    assert_eq!(
        second_miner.calls(),
        0,
        "the cached prompt made no model call"
    );
    assert_eq!(second.hits, first.hits);
}

#[test]
fn dry_run_counts_chunks_without_a_call() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = fixture(dir.path(), "[]");
    let mut miner = FixtureMiner::load(&path).expect("miner");
    let mut options = options(&dir.path().join("cache"));
    options.dry_run = true;
    let outcome = run_map(&catalog(), &transcript(), &options, &mut miner).expect("dry run");
    assert!(outcome.dry_run);
    assert_eq!(outcome.chunks, 1);
    assert!(outcome.chars > 0);
    assert_eq!(miner.calls(), 0);
}

#[test]
fn a_failed_chunk_is_visible_and_the_others_still_work() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = fixture(dir.path(), "[]");
    let mut miner = FixtureMiner::load(&path).expect("miner");
    let outcome = run_map(
        &catalog(),
        &transcript(),
        &options(&dir.path().join("cache")),
        &mut miner,
    )
    .expect("map");
    assert_eq!(outcome.errors.len(), 1);
    assert_eq!(outcome.errors[0].chunk, 0);
    assert!(outcome.hits.is_empty());
}
