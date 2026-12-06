use super::*;
use crate::miner::FixtureMiner;
use crate::outline::catalog;
use std::os::unix::fs::PermissionsExt;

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
        concurrency: 1,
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
fn a_cache_hit_does_not_write_or_change_its_model() {
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = dir.path().join("cache");
    let path = fixture(
        dir.path(),
        r#"[{"answer":{"hits":[{"item":"tools.felt-types","start":0,"end":10,"quote":"100% wool felt","kind":"demo","confidence":0.9}],"signals":[]}}]"#,
    );
    let mut first = FixtureMiner::load(&path).expect("miner");
    run_map(&catalog(), &transcript(), &options(&cache), &mut first).expect("first");
    let file = std::fs::read_dir(cache.join("s1"))
        .expect("cache dir")
        .next()
        .expect("entry")
        .expect("file")
        .path();
    let before: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).expect("cache")).expect("json");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o444)).expect("read-only");

    std::fs::write(&path, r#"{"chunks":[]}"#).expect("empty fixture");
    let mut second = FixtureMiner::load(&path).expect("miner");
    let mut changed = options(&cache);
    changed.model = Some("other/model".into());
    let outcome = run_map(&catalog(), &transcript(), &changed, &mut second).expect("cached");
    assert_eq!(outcome.cached, 1);
    assert!(outcome.warnings.is_empty());
    let after: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).expect("cache")).expect("json");
    assert_eq!(before["model"], after["model"]);
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).expect("restore");
}

#[test]
fn a_cache_write_failure_keeps_the_answer() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = fixture(
        dir.path(),
        r#"[{"answer":{"hits":[{"item":"tools.felt-types","start":0,"end":10,"quote":"100% wool felt","kind":"demo","confidence":0.9}],"signals":[]}}]"#,
    );
    let mut miner = FixtureMiner::load(&path).expect("miner");
    let mut options = options(&PathBuf::from("/dev/null/cache"));
    options.cache = PathBuf::from("/dev/null/cache");
    let outcome = run_map(&catalog(), &transcript(), &options, &mut miner).expect("map");
    assert_eq!(outcome.hits["tools.felt-types"].len(), 1);
    assert!(!outcome.warnings.is_empty());
}

#[test]
fn no_cache_leaves_the_cache_untouched() {
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = dir.path().join("cache");
    let path = fixture(dir.path(), r#"[{"answer":{"hits":[],"signals":[]}}]"#);
    let mut miner = FixtureMiner::load(&path).expect("miner");
    let mut options = options(&cache);
    options.no_cache = true;
    run_map(&catalog(), &transcript(), &options, &mut miner).expect("map");
    assert!(!cache.exists());
}

#[test]
fn an_invalid_fixture_answer_does_not_shift_later_replies() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = fixture(
        dir.path(),
        r#"[{"answer":null},{"answer":{"hits":[{"item":"tools.felt-types","start":0,"end":10,"quote":"wool felt","kind":"demo","confidence":0.9}],"signals":[]}}]"#,
    );
    let mut miner = FixtureMiner::load(&path).expect("miner");
    let outcome = run_map(
        &catalog(),
        &transcript(),
        &options(&dir.path().join("cache")),
        &mut miner,
    )
    .expect("map");
    assert_eq!(outcome.errors.len(), 1);
    assert!(outcome.hits.is_empty(), "{:?}", outcome.hits);
}

#[test]
fn an_invalid_fixture_answer_only_fails_its_own_chunk() {
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = dir.path().join("cache");
    let path = fixture(
        dir.path(),
        r#"[{"answer":null},{"answer":{"hits":[],"signals":[]}}]"#,
    );
    let mut miner = FixtureMiner::load(&path).expect("miner");
    let mut options = options(&cache);
    options.max_chars = 8;
    options.overlap = 0;
    let outcome = run_map(&catalog(), &transcript(), &options, &mut miner).expect("map");
    assert_eq!(outcome.chunks, 2);
    assert_eq!(outcome.errors.len(), 1);
    assert_eq!(outcome.errors[0].chunk, 0);
    assert!(outcome.errors.iter().all(|error| error.chunk == 0));
}

#[test]
fn a_null_fixture_answer_is_a_visible_chunk_error() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = fixture(dir.path(), r#"[{"answer":null}]"#);
    let mut miner = FixtureMiner::load(&path).expect("miner");
    let outcome = run_map(
        &catalog(),
        &transcript(),
        &options(&dir.path().join("cache")),
        &mut miner,
    )
    .expect("map");
    assert_eq!(outcome.errors.len(), 1);
    assert!(outcome.hits.is_empty());
}

#[test]
fn a_steps_shaped_map_answer_is_rejected() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = fixture(
        dir.path(),
        r#"[{"answer":{"steps":[{"step":"x","status":"shown"}]}}]"#,
    );
    let mut miner = FixtureMiner::load(&path).expect("miner");
    let outcome = run_map(
        &catalog(),
        &transcript(),
        &options(&dir.path().join("cache")),
        &mut miner,
    )
    .expect("map");
    assert_eq!(outcome.errors.len(), 1);
    assert!(outcome.errors[0].error.contains("hits/signals"));
    assert!(outcome.hits.is_empty());
}

#[test]
fn a_legacy_cache_file_is_still_read() {
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = dir.path().join("cache");
    let path = fixture(dir.path(), "[]");
    let chunks = chunk_transcript(&transcript(), 9_000, 2);
    let prompt = build_map_prompt(&catalog(), &chunks[0], 1, "s1");
    let hash = prompt_hash(&prompt);
    let legacy = cache.join("s1").join(format!("0-{hash:016x}.json"));
    std::fs::create_dir_all(legacy.parent().expect("parent")).expect("cache dir");
    let entry = CacheEntry {
        prompt_hash: hash,
        model: "legacy/model".into(),
        cost: None,
        tokens: None,
        chars: 0,
        truncated: false,
        answer: serde_json::json!({"hits": [], "signals": []}),
    };
    std::fs::write(&legacy, serde_json::to_string(&entry).expect("json")).expect("cache");
    let mut miner = FixtureMiner::load(&path).expect("miner");
    let outcome = run_map(&catalog(), &transcript(), &options(&cache), &mut miner).expect("map");
    assert_eq!(outcome.cached, 1);
    assert_eq!(miner.calls(), 0);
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

#[cfg(unix)]
#[test]
fn the_live_miner_pins_general_and_parses_ndjson() {
    use crate::miner::OpencodeMiner;
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    let dir = tempfile::tempdir().expect("temp dir");
    let bin = dir.path().join("opencode.sh");
    std::fs::write(
        &bin,
        "#!/bin/sh\n\
         [ \"$1\" = run ] || exit 3\n\
         [ \"$2\" = --format ] && [ \"$3\" = json ] || exit 4\n\
         [ \"$8\" = --agent ] && [ \"$9\" = general ] || exit 5\n\
         printf '%s\\n' '{\"type\":\"text\",\"part\":{\"text\":\"{\\\"hits\\\":[{\\\"item\\\":\\\"tools.felt-types\\\",\\\"start\\\":0,\\\"end\\\":10,\\\"quote\\\":\\\"100% wool felt\\\",\\\"kind\\\":\\\"demo\\\",\\\"confidence\\\":0.9}],\\\"signals\\\":[]}\"}}'\n",
    )
    .expect("script");
    let mut permissions = std::fs::metadata(&bin).expect("stat").permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&bin, permissions).expect("chmod");

    let cache = dir.path().join("cache");
    let mut miner = OpencodeMiner::new(Some("test/model".into()), Duration::from_secs(10));
    miner.bin = bin;
    let outcome = run_map(&catalog(), &transcript(), &options(&cache), &mut miner).expect("map");
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(outcome.hits["tools.felt-types"].len(), 1);
    assert_eq!(outcome.cached, 0);
}

#[test]
fn concurrent_chunks_match_the_sequential_outcome() {
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = dir.path().join("cache");
    let path = fixture(
        dir.path(),
        r#"[{"answer":{"hits":[{"item":"tools.felt-types","start":0,"end":10,"quote":"100% wool felt","kind":"demo","confidence":0.9}],"signals":[]}},{"answer":{"hits":[],"signals":[]}}]"#,
    );
    let mut options = options(&cache);
    options.max_chars = 8;
    options.overlap = 0;
    let mut sequential = FixtureMiner::load(&path).expect("miner");
    let expected =
        run_map(&catalog(), &transcript(), &options, &mut sequential).expect("sequential map");
    assert_eq!(expected.chunks, 2);

    let _ = std::fs::remove_dir_all(&cache);
    let mut concurrent = FixtureMiner::load(&path).expect("miner");
    options.concurrency = 2;
    let actual =
        run_map(&catalog(), &transcript(), &options, &mut concurrent).expect("concurrent map");
    assert_eq!(actual.hits, expected.hits);
    assert_eq!(actual.signals, expected.signals);
    assert_eq!(actual.errors, expected.errors);
    assert_eq!(actual.cached, 0);
}

#[derive(Clone)]
struct SlowMiner {
    in_flight: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    max_in_flight: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    fail_once: std::sync::Arc<std::sync::atomic::AtomicBool>,
    barrier: std::sync::Arc<std::sync::Barrier>,
}

impl SlowMiner {
    fn new(fail_once: bool) -> Self {
        Self {
            in_flight: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            max_in_flight: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            calls: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            fail_once: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(fail_once)),
            barrier: std::sync::Arc::new(std::sync::Barrier::new(2)),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn max_in_flight(&self) -> usize {
        self.max_in_flight.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl Miner for SlowMiner {
    fn worker(&self) -> Option<Box<dyn Miner + Send>> {
        Some(Box::new(self.clone()))
    }

    fn map(&mut self, _prompt: &str, _title: &str, chunk: usize) -> Result<MapReply, CourseError> {
        use std::sync::atomic::Ordering;
        let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_in_flight.fetch_max(now, Ordering::SeqCst);
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        if call < 2 {
            // Both first calls must be inside `map` before either leaves.
            self.barrier.wait();
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        if chunk == 1 && self.fail_once.swap(false, Ordering::SeqCst) {
            return Err(CourseError::Mining("once".into()));
        }
        Ok(MapReply {
            answer: serde_json::json!({"hits": [], "signals": []}),
            ..MapReply::default()
        })
    }
}

#[test]
fn concurrent_workers_run_together_and_retry_once() {
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = dir.path().join("cache");
    let mut options = options(&cache);
    options.max_chars = 8;
    options.overlap = 0;
    options.concurrency = 2;
    let mut miner = SlowMiner::new(true);
    let outcome = run_map(&catalog(), &transcript(), &options, &mut miner).expect("map");
    assert_eq!(outcome.chunks, 2);
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(miner.max_in_flight(), 2, "both chunks were in flight");
    assert_eq!(miner.calls(), 3, "two prefetched calls plus one retry");
}

#[test]
fn concurrent_cache_hits_make_no_calls() {
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = dir.path().join("cache");
    let path = fixture(
        dir.path(),
        r#"[{"answer":{"hits":[],"signals":[]}},{"answer":{"hits":[],"signals":[]}}]"#,
    );
    let mut options = options(&cache);
    options.max_chars = 8;
    options.overlap = 0;
    let mut first = FixtureMiner::load(&path).expect("miner");
    run_map(&catalog(), &transcript(), &options, &mut first).expect("first map");

    options.concurrency = 3;
    let mut miner = SlowMiner::new(false);
    let outcome = run_map(&catalog(), &transcript(), &options, &mut miner).expect("cached map");
    assert_eq!(outcome.cached, 2);
    assert_eq!(miner.calls(), 0, "cache hits made no model call");
}
