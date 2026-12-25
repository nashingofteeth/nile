use super::*;

fn product(source: &Path, size: u64, mtime_secs: u64, mtime_nanos: u32) -> AnalysisProduct {
    AnalysisProduct {
        version: PRODUCT_VERSION,
        analyzer: AnalyzerInfo {
            name: "mean-luma".to_string(),
            version: 1,
        },
        sample: ProductSample {
            version: 1,
            key: "0123456789abcdef".to_string(),
            params: "fedcba9876543210".to_string(),
            source: SourceSignature {
                source: source.display().to_string(),
                source_arg: source.display().to_string(),
                source_size: size,
                source_mtime_secs: mtime_secs,
                source_mtime_nanos: mtime_nanos,
            },
        },
        result: ProductResult::MeanLuma {
            luma_milli: vec![53_000, 52_750],
        },
    }
}

fn product_in(dir: &Path) -> AnalysisProduct {
    product(&dir.join("red.mp4"), 1234, 1_700_000_000, 42)
}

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

fn audio_product(dir: &Path) -> AnalysisProduct {
    let mut product = product_in(dir);
    product.analyzer = AnalyzerInfo {
        name: "audio-levels".to_string(),
        version: 1,
    };
    product.result = ProductResult::AudioLevels {
        start: s(0),
        sample_rate: 48_000,
        channels: 1,
        window_samples: 2,
        windows: vec![
            AudioWindowLevel {
                start: 0,
                samples: 2,
                rms_millionths: 500_000,
                peak_millionths: 500_000,
            },
            AudioWindowLevel {
                start: 2,
                samples: 1,
                rms_millionths: 0,
                peak_millionths: 0,
            },
        ],
    };
    product
}

fn external_product(data: serde_json::Value) -> AnalysisProduct {
    let mut product = product_in(Path::new("/media"));
    product.analyzer = AnalyzerInfo {
        name: "clip-expert".to_string(),
        version: 1,
    };
    product.result = ProductResult::External {
        schema: "clip.frame_stats/1".to_string(),
        data,
    };
    product
}

#[test]
fn a_product_store_round_trips_and_import_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("nile.json");
    let store = ProductStore::at(&project);
    let product = product_in(dir.path());
    let hash = store.import(&product).unwrap();
    assert_eq!(hash, product.hash());
    assert!(is_product_hash(&hash), "{hash}");
    assert_eq!(store.load(&hash).unwrap(), product);
    assert_eq!(store.import(&product).unwrap(), hash, "same content");
    assert_eq!(
        store.dir().unwrap(),
        crate::state::state_dir(&project)
            .join("analysis")
            .join("products")
    );
    // The file is human-readable and newline-terminated.
    let text = std::fs::read_to_string(store.dir().unwrap().join(&hash)).unwrap();
    assert!(text.ends_with('\n'));
    assert!(text.contains("\"mean_luma\""));
}

#[test]
fn adopting_a_staged_product_validates_its_address_and_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let store = ProductStore::at(&dir.path().join("nile.json"));
    let product = product_in(dir.path());
    let hash = product.hash();
    let stage = dir.path().join("stage");
    std::fs::create_dir(&stage).unwrap();
    let staged = stage.join("product.json");
    let mut bytes = product.canonical_bytes();
    bytes.push(b'\n');
    std::fs::write(&staged, &bytes).unwrap();

    assert_eq!(store.adopt(&product, &staged, &hash).unwrap(), hash);
    assert!(!staged.exists(), "the staged copy moved into the store");
    assert_eq!(store.load(&hash).unwrap(), product);

    // Same bytes at the same address are idempotent, including from a
    // second staging directory.
    std::fs::write(&staged, &bytes).unwrap();
    assert_eq!(store.adopt(&product, &staged, &hash).unwrap(), hash);
    assert!(!staged.exists());

    // A wrong address is refused even when the bytes are fine.
    std::fs::write(&staged, &bytes).unwrap();
    let error = store
        .adopt(&product, &staged, "a1-0000000000000000")
        .unwrap_err();
    assert!(matches!(error, ProductError::Corrupt(..)), "{error}");
    assert!(staged.exists(), "a refusal leaves the staged file alone");

    // A valid address with non-canonical bytes is refused too.
    std::fs::write(&staged, serde_json::to_vec_pretty(&product).unwrap()).unwrap();
    let error = store.adopt(&product, &staged, &hash).unwrap_err();
    assert!(matches!(error, ProductError::Corrupt(..)), "{error}");

    // A staged symlink or directory is not a regular product file.
    let real = stage.join("real.json");
    std::fs::write(&real, &bytes).unwrap();
    #[cfg(unix)]
    {
        let link = stage.join("link.json");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let error = store.adopt(&product, &link, &hash).unwrap_err();
        assert!(matches!(error, ProductError::Invalid(_)), "{error}");
        let error = store.adopt(&product, &stage, &hash).unwrap_err();
        assert!(matches!(error, ProductError::Invalid(_)), "{error}");
    }
}

#[test]
fn product_staleness_follows_the_recorded_source_signature() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("clip.mp4");
    std::fs::write(&source, b"first").unwrap();
    let meta = std::fs::metadata(&source).unwrap();
    let (secs, nanos) = meta
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| (d.as_secs(), d.subsec_nanos()))
        .unwrap();
    let mut product = product_in(dir.path());
    product.sample.source = SourceSignature {
        source: source.display().to_string(),
        source_arg: source.display().to_string(),
        source_size: meta.len(),
        source_mtime_secs: secs,
        source_mtime_nanos: nanos,
    };
    assert_eq!(product.freshness(), Freshness::Fresh);

    // Same size, moved mtime: the signature no longer matches.
    let file = std::fs::File::options().write(true).open(&source).unwrap();
    file.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5))
        .unwrap();
    drop(file);
    assert_eq!(product.freshness(), Freshness::Stale);

    // Gone: still readable, judged offline rather than stale.
    std::fs::remove_file(&source).unwrap();
    assert_eq!(product.freshness(), Freshness::Offline);
}

#[test]
fn bounded_product_reads_refuse_and_listing_skips_oversized_files() {
    let dir = tempfile::tempdir().unwrap();
    let store = ProductStore::at(&dir.path().join("nile.json"));
    let hash = store.import(&product_in(dir.path())).unwrap();
    let len = std::fs::metadata(store.dir().unwrap().join(&hash))
        .unwrap()
        .len();
    assert!(matches!(
        store.get_with_limit(&hash, len - 1),
        Err(ProductError::TooLarge { .. })
    ));
    assert!(
        store.list_with_limit(len - 1).unwrap().is_empty(),
        "an oversized product is skipped before parsing"
    );
    assert_eq!(store.list_with_limit(len).unwrap().len(), 1);
}

#[test]
fn a_bad_product_address_is_refused_before_it_touches_a_path() {
    let dir = tempfile::tempdir().unwrap();
    let store = ProductStore::at(&dir.path().join("nile.json"));
    for bad in [
        "",
        "product",
        "a1-",
        "a1-xyz",
        "a1-000000000000000",
        "a1-00000000000000000",
        "a1-000000000000000G",
        "a1-0000000000000000/../nile.json",
        "../a1-0000000000000000",
        "A1-0000000000000000",
    ] {
        let error = store.load(bad).unwrap_err();
        assert!(
            matches!(error, ProductError::Invalid(_)),
            "{bad:?}: {error}"
        );
    }
    assert!(
        store.load("a1-0000000000000000").is_err(),
        "a valid but absent address"
    );
}

#[test]
fn listing_summarizes_each_result_family_without_loading_it() {
    let dir = tempfile::tempdir().unwrap();
    let store = ProductStore::at(&dir.path().join("nile.json"));
    assert!(store.list().unwrap().is_empty(), "a missing store is empty");

    let luma = product_in(dir.path());
    let luma_hash = store.import(&luma).unwrap();
    let mut audio = product_in(dir.path());
    audio.result = ProductResult::AudioLevels {
        start: s(0),
        sample_rate: 8000,
        channels: 1,
        window_samples: 2,
        windows: vec![AudioWindowLevel {
            start: 0,
            samples: 1,
            rms_millionths: 1,
            peak_millionths: 1,
        }],
    };
    let audio_hash = store.import(&audio).unwrap();

    let listed = store.list().unwrap();
    assert_eq!(listed.len(), 2, "{listed:?}");
    let summary = listed
        .iter()
        .find(|summary| summary.hash == luma_hash)
        .expect("the luma product");
    assert_eq!(summary.result, ProductKind::MeanLuma);
    assert_eq!(summary.frames, Some(2));
    assert_eq!(summary.windows, None);
    assert_eq!(summary.version, PRODUCT_VERSION);
    assert_eq!(summary.sample_version, luma.sample.version);
    assert_eq!(summary.analyzer.name, "mean-luma");

    let audio_summary = listed
        .iter()
        .find(|summary| summary.hash == audio_hash)
        .expect("the audio product");
    assert_eq!(audio_summary.result, ProductKind::AudioLevels);
    assert_eq!(audio_summary.frames, None);
    assert_eq!(audio_summary.windows, Some(1));
    assert_eq!(store.get(&audio_hash).unwrap(), audio);
}

#[test]
fn an_external_product_round_trips_and_summarizes_its_schema() {
    let dir = tempfile::tempdir().unwrap();
    let store = ProductStore::at(&dir.path().join("nile.json"));
    let product = external_product(serde_json::json!({ "frames": 2, "mean": 0.5 }));
    let hash = store.import(&product).unwrap();
    assert_eq!(store.get(&hash).unwrap(), product);

    let listed = store.list().unwrap();
    assert_eq!(listed.len(), 1);
    let summary = &listed[0];
    assert_eq!(summary.result, ProductKind::External);
    assert_eq!(summary.schema.as_deref(), Some("clip.frame_stats/1"));
    // nile does not claim a frame or window count for an opaque payload.
    assert_eq!(summary.frames, None);
    assert_eq!(summary.windows, None);
    // The typed summaries stay schema-free, so the wire shape is unchanged
    // for them.
    assert_eq!(
        ProductSummary::of(hash, &product).schema.as_deref(),
        Some("clip.frame_stats/1")
    );
}

#[test]
fn listing_skips_foreign_and_corrupt_products_and_get_refuses_corrupt() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("nile.json");
    let store = ProductStore::at(&project);
    let hash = store.import(&product_in(dir.path())).unwrap();
    let root = store.dir().unwrap().to_path_buf();
    std::fs::write(root.join("notes.txt"), b"foreign").unwrap();
    let corrupt = "a1-0000000000000000";
    std::fs::write(root.join(corrupt), b"{ not json").unwrap();
    let valid = product_in(dir.path());
    let moved = "a1-1111111111111111";
    std::fs::write(root.join(moved), valid.canonical_bytes()).unwrap();

    let listed = store.list().unwrap();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].hash, hash);
    assert!(matches!(store.get(corrupt), Err(ProductError::Json(_))));
    assert!(matches!(store.get(moved), Err(ProductError::Corrupt(..))));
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

#[test]
fn audio_levels_round_trip_with_integer_amplitudes() {
    let dir = tempfile::tempdir().unwrap();
    let store = ProductStore::at(&dir.path().join("nile.json"));
    let product = audio_product(dir.path());
    let hash = store.import(&product).unwrap();
    assert!(hash.starts_with("a1-"), "{hash}");
    assert_eq!(store.load(&hash).unwrap(), product);
    let text = String::from_utf8(product.canonical_bytes()).unwrap();
    assert!(text.contains("\"kind\":\"audio_levels\""), "{text}");
    assert!(text.contains("\"rms_millionths\":500000"), "{text}");
    assert!(text.contains("\"peak_millionths\":500000"), "{text}");
    assert!(!text.contains(".0,"), "amplitudes stay integers: {text}");
}

#[test]
fn an_empty_product_store_loads_nothing_and_refuses_writes() {
    let store = ProductStore::empty();
    assert_eq!(store.dir(), None);
    assert!(matches!(
        store.load("a1-0000000000000000"),
        Err(ProductError::NotFound(_))
    ));
    let product = product(Path::new("/media/red.mp4"), 1, 2, 3);
    assert!(matches!(store.import(&product), Err(ProductError::NoStore)));
}
