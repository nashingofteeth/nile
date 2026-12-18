use super::*;

fn word(text: &str, start: i64, end: i64) -> Word {
    Word {
        text: text.to_string(),
        start: s(start),
        end: s(end),
    }
}

fn sample() -> Transcript {
    Transcript::new(1, vec![word("two", 1, 2), word("take", 0, 1)])
}

#[test]
fn new_sorts_the_words_and_keeps_duplicates() {
    let transcript = Transcript::new(7, vec![word("b", 2, 3), word("a", 0, 1), word("a", 0, 1)]);
    let texts: Vec<&str> = transcript
        .words
        .iter()
        .map(|word| word.text.as_str())
        .collect();
    assert_eq!(texts, ["a", "a", "b"]);
    assert_eq!(transcript.version, TRANSCRIPT_VERSION);
    assert_eq!(transcript.asset, 7);
}

#[test]
fn a_transcript_input_reads_a_words_array() {
    let input: TranscriptInput =
        serde_json::from_str(r#"{"words":[{"text":"hi","start":"0/1","end":"1/2"}]}"#).unwrap();
    assert_eq!(input.words.len(), 1);
    assert_eq!(input.words[0].text, "hi");
    assert_eq!(input.words[0].start, Seconds::new(0, 1));
    assert_eq!(input.words[0].end, Seconds::new(1, 2));
}

#[test]
fn the_hash_spelling_is_stable() {
    // Hard-coded so a field rename, a serialiser change or a hash tweak
    // cannot silently re-address every stored transcript.
    let transcript = Transcript::new(1, vec![word("take", 0, 1), word("two", 1, 2)]);
    assert_eq!(transcript.hash(), "t1-d2d70167b35e1c23");
    // Same words in another order are the same address.
    let reordered = Transcript::new(1, vec![word("two", 1, 2), word("take", 0, 1)]);
    assert_eq!(reordered.hash(), transcript.hash());
}

#[test]
fn canonical_bytes_ignore_the_input_order() {
    let mut transcript = sample();
    transcript.words.reverse();
    let canonical = Transcript {
        version: transcript.version,
        asset: transcript.asset,
        words: transcript.sorted(),
    };
    assert_eq!(
        transcript.canonical_bytes(),
        serde_json::to_vec(&canonical).unwrap()
    );
    assert!(
        std::str::from_utf8(&transcript.canonical_bytes())
            .unwrap()
            .contains("\"start\":\"0/1\"")
    );
}

#[test]
fn a_store_round_trips_and_import_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("nile.json");
    let store = TranscriptStore::at(&project);
    let transcript = sample();
    let hash = store.import(&transcript).unwrap();
    assert_eq!(hash, transcript.hash());
    assert_eq!(store.load(&hash).unwrap(), transcript);
    assert_eq!(store.import(&transcript).unwrap(), hash, "same content");
    assert_eq!(
        store.dir().unwrap(),
        crate::state::state_dir(&project)
            .join("analysis")
            .join("transcripts")
    );
    // The file is human-readable and newline-terminated.
    let text = std::fs::read_to_string(store.dir().unwrap().join(&hash)).unwrap();
    assert!(text.ends_with('\n'));
    assert!(text.contains("\"take\""));
}

#[test]
fn a_pretty_printed_file_at_the_address_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let store = TranscriptStore::at(&dir.path().join("nile.json"));
    let transcript = sample();
    let hash = store.import(&transcript).unwrap();
    let path = store.dir().unwrap().join(&hash);
    std::fs::write(&path, serde_json::to_string_pretty(&transcript).unwrap()).unwrap();

    // `load` re-serialises before hashing; `import` must agree instead of
    // calling equivalent JSON a collision.
    assert_eq!(store.load(&hash).unwrap(), transcript);
    assert_eq!(store.import(&transcript).unwrap(), hash);
}

#[test]
fn a_reordered_file_at_the_address_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let store = TranscriptStore::at(&dir.path().join("nile.json"));
    let transcript = sample();
    let hash = store.import(&transcript).unwrap();
    let path = store.dir().unwrap().join(&hash);

    let mut reordered = transcript.clone();
    reordered.words.reverse();
    std::fs::write(&path, serde_json::to_vec(&reordered).unwrap()).unwrap();

    // The address is canonical content, not field order: `load` accepts
    // the reordered file and `import` must see the same transcript.
    assert_eq!(store.load(&hash).unwrap(), reordered);
    assert_eq!(store.import(&transcript).unwrap(), hash);
}

#[test]
fn a_future_version_is_named_before_the_hash() {
    let dir = tempfile::tempdir().unwrap();
    let store = TranscriptStore::at(&dir.path().join("nile.json"));
    let mut transcript = sample();
    transcript.version = TRANSCRIPT_VERSION + 1;
    let hash = transcript.hash();
    std::fs::create_dir_all(store.dir().unwrap()).unwrap();
    std::fs::write(
        store.dir().unwrap().join(&hash),
        transcript.canonical_bytes(),
    )
    .unwrap();

    let error = store.load(&hash).unwrap_err();
    assert!(
        error.to_string().contains("unsupported transcript version"),
        "{error}"
    );
}

#[test]
fn bounded_reads_refuse_and_listing_skips_oversized_files() {
    let dir = tempfile::tempdir().unwrap();
    let store = TranscriptStore::at(&dir.path().join("nile.json"));
    let hash = store.import(&sample()).unwrap();
    let len = std::fs::metadata(store.dir().unwrap().join(&hash))
        .unwrap()
        .len();
    assert!(matches!(
        store.get_with_limit(&hash, len - 1),
        Err(AnalysisError::TooLarge { .. })
    ));
    assert!(
        store.list_with_limit(len - 1).unwrap().is_empty(),
        "an oversized entry is skipped before parsing"
    );
    assert_eq!(store.list_with_limit(len).unwrap().len(), 1);
}

#[test]
fn a_bad_address_is_refused_before_it_touches_a_path() {
    let dir = tempfile::tempdir().unwrap();
    let store = TranscriptStore::at(&dir.path().join("nile.json"));
    for bad in [
        "",
        "take",
        "t1-",
        "t1-xyz",
        "t1-000000000000000",
        "t1-00000000000000000",
        "t1-000000000000000G",
        "t1-0000000000000000/../nile.json",
        "../t1-0000000000000000",
        "t1-000000000000000A",
    ] {
        let error = store.load(bad).unwrap_err();
        assert!(
            matches!(error, AnalysisError::Invalid(_)),
            "{bad:?}: {error}"
        );
    }
    assert!(
        store.load("t1-0000000000000000").is_err(),
        "a valid but absent address"
    );
}

#[test]
fn corrupt_content_and_a_mismatched_address_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let store = TranscriptStore::at(&dir.path().join("nile.json"));
    let hash = store.import(&sample()).unwrap();
    let path = store.dir().unwrap().join(&hash);

    std::fs::write(&path, b"not json\n").unwrap();
    assert!(matches!(store.load(&hash), Err(AnalysisError::Json(_))));

    // Valid JSON under the wrong address is a corrupt store, not a
    // silently different transcript.
    let moved = store.dir().unwrap().join("t1-0000000000000000");
    std::fs::write(&moved, serde_json::to_vec(&sample()).unwrap()).unwrap();
    assert!(matches!(
        store.load("t1-0000000000000000"),
        Err(AnalysisError::Corrupt(..))
    ));
}

#[test]
fn two_different_transcripts_cannot_share_an_address() {
    let dir = tempfile::tempdir().unwrap();
    let store = TranscriptStore::at(&dir.path().join("nile.json"));
    let hash = store.import(&sample()).unwrap();
    let path = store.dir().unwrap().join(&hash);
    let mut other = sample();
    other.asset = 2;
    std::fs::write(&path, other.canonical_bytes()).unwrap();
    assert!(matches!(
        store.import(&sample()),
        Err(AnalysisError::Corrupt(..))
    ));
}

#[test]
fn an_empty_store_loads_nothing_and_refuses_writes() {
    let store = TranscriptStore::empty();
    assert_eq!(store.dir(), None);
    assert!(matches!(
        store.load("t1-0000000000000000"),
        Err(AnalysisError::NotFound(_))
    ));
    assert!(matches!(
        store.import(&sample()),
        Err(AnalysisError::NoStore)
    ));
}

#[test]
fn validation_refuses_impossible_words() {
    let cases = [
        (word("", 0, 1), "empty text"),
        (word("a", -1, 1), "before zero"),
        (word("a", 1, 1), "ends before"),
        (word("a", 2, 1), "ends before"),
    ];
    for (bad, needle) in cases {
        let transcript = Transcript {
            version: TRANSCRIPT_VERSION,
            asset: 1,
            words: vec![bad],
        };
        let error = transcript.validate(None).unwrap_err().to_string();
        assert!(error.contains(needle), "{error}");
    }
    let mut wrong_version = sample();
    wrong_version.version = 2;
    assert!(
        wrong_version
            .validate(None)
            .unwrap_err()
            .to_string()
            .contains("version")
    );
    assert!(sample().validate(None).is_ok());
    assert!(sample().validate(Some(s(2))).is_ok(), "end == duration");
    let error = sample().validate(Some(s(1))).unwrap_err().to_string();
    assert!(error.contains("past the asset"), "{error}");
}

#[test]
fn listing_returns_summaries_and_skips_foreign_or_corrupt_entries() {
    let dir = tempfile::tempdir().unwrap();
    let store = TranscriptStore::at(&dir.path().join("nile.json"));
    assert!(store.list().unwrap().is_empty(), "a missing store is empty");

    let first = sample();
    let second = Transcript::new(2, vec![word("three", 0, 1)]);
    let first_hash = store.import(&first).unwrap();
    let second_hash = store.import(&second).unwrap();

    // Names that are not transcript addresses are not entries; a member that
    // no longer validates is a miss, never a listing failure.
    std::fs::write(store.dir().unwrap().join("notes.txt"), b"not a transcript").unwrap();
    std::fs::write(store.dir().unwrap().join("t1-0000000000000000"), b"{}").unwrap();

    let mut listed = store.list().unwrap();
    listed.sort_by(|a, b| a.hash.cmp(&b.hash));
    assert_eq!(listed.len(), 2, "{listed:?}");
    assert!(listed.iter().any(|summary| summary.hash == first_hash));
    let summary = listed
        .iter()
        .find(|summary| summary.hash == second_hash)
        .expect("the second transcript");
    assert_eq!(summary.asset, 2);
    assert_eq!(summary.words, 1);
    assert_eq!(store.get(&first_hash).unwrap(), first);

    // The read does not rewrite the store: every member is still present.
    assert!(store.dir().unwrap().join(&first_hash).is_file());
    assert!(store.dir().unwrap().join(&second_hash).is_file());
}

#[test]
fn transcripts_and_products_are_separate_stores() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("nile.json");
    let transcripts = TranscriptStore::at(&project);
    let products = ProductStore::at(&project);
    assert!(transcripts.load("a1-0000000000000000").is_err());
    assert!(products.load("t1-0000000000000000").is_err());
    std::fs::create_dir_all(transcripts.dir().unwrap()).unwrap();
    std::fs::write(
        transcripts.dir().unwrap().join("t1-0000000000000000"),
        br#"{"frames":1,"width":1}"#,
    )
    .unwrap();
    assert!(
        transcripts.load("t1-0000000000000000").is_err(),
        "a sample-shaped payload is not a transcript"
    );
}
