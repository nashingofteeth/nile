//! Analysis products that live beside the project: transcripts and analyzer
//! products.
//!
//! Both are **content-addressed**, not named: the payload is serialised in a
//! canonical form, hashed with FNV-1a 64, and stored under
//! `.nile/<stem>/analysis/` — `transcripts/t1-<16 hex>` for words,
//! `products/a1-<16 hex>` for an analyzer's output. The `Expectation::WordsComplete`
//! payload names a transcript hash, so a transcript can be re-imported, edited
//! and re-imported without an expectation silently describing different words:
//! a changed transcript gets a new address, while the old address keeps naming
//! exactly the old words. The store never deletes an address; the guarantee is
//! "the hash always means the same words", not "the old words disappear".
//!
//! A product additionally records the sample and source signature it was
//! computed from. That signature is what freshness is judged against, not a
//! live cache key: a removed source or a pruned sample leaves the product
//! readable (an offline analysis pass), while a source whose size or mtime
//! moved makes it stale. A sample- or product-schema bump is *incompatible*
//! instead.
//!
//! The stores are deliberately outside `nile.json`: words and analysis change
//! on their own schedule and a project file is a hand-editable document.
//! [`TranscriptStore`] and [`ProductStore`] keep the root as
//! `Option<PathBuf>`, so a report-only caller (a unit test, a check with no
//! project file) says "no store" with [`TranscriptStore::empty`] instead of an
//! empty string path that would accidentally resolve to `.nile/...` in the
//! working directory.
//!
//! No dependency buys the hash: FNV-1a 64 is a dozen lines, and the stores'
//! contract (stable spelling, strict validation, atomic writes) is ours to
//! keep, not a crate's to change.

mod product;
mod sidecar;
mod transcript;
mod validation;

pub use product::{
    AnalysisProduct, AnalyzerInfo, AudioWindowLevel, BOX_MIN_SIDE, BoxRect, DetectedBox, FrameBoxes,
    Freshness, PRODUCT_VERSION, ProductResult, ProductSample, SAMPLE_VERSION, SampleGrid,
    SourceSignature, SubjectKey, sort_detected_boxes,
};
pub use sidecar::{
    AnalysisError, AnalysisStores, ProductError, ProductStore, TranscriptStore, is_product_hash,
    is_transcript_hash,
};
pub use transcript::{TRANSCRIPT_VERSION, Transcript, TranscriptInput, Word};

/// FNV-1a 64. Stable spelling matters more than collision resistance here:
/// the address is a name for local content, not a security boundary.
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::Seconds;
    use std::path::Path;

    fn s(n: i64) -> Seconds {
        Seconds::from_integer(n)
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

    #[test]
    fn new_sorts_the_words_and_keeps_duplicates() {
        let transcript =
            Transcript::new(7, vec![word("b", 2, 3), word("a", 0, 1), word("a", 0, 1)]);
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
        let store = TranscriptStore::at(&dir.path().join("nile.json"));
        let transcript = sample();
        let hash = store.import(&transcript).unwrap();
        assert_eq!(hash, transcript.hash());
        assert_eq!(store.load(&hash).unwrap(), transcript);
        assert_eq!(store.import(&transcript).unwrap(), hash, "same content");
        assert!(
            store
                .dir()
                .unwrap()
                .ends_with(".nile/nile/analysis/transcripts"),
            "{:?}",
            store.dir()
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
    fn a_product_store_round_trips_and_import_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let store = ProductStore::at(&dir.path().join("nile.json"));
        let product = product_in(dir.path());
        let hash = store.import(&product).unwrap();
        assert_eq!(hash, product.hash());
        assert!(is_product_hash(&hash), "{hash}");
        assert_eq!(store.load(&hash).unwrap(), product);
        assert_eq!(store.import(&product).unwrap(), hash, "same content");
        assert!(
            store
                .dir()
                .unwrap()
                .ends_with(".nile/nile/analysis/products"),
            "{:?}",
            store.dir()
        );
        // The file is human-readable and newline-terminated.
        let text = std::fs::read_to_string(store.dir().unwrap().join(&hash)).unwrap();
        assert!(text.ends_with('\n'));
        assert!(text.contains("\"mean_luma\""));
    }

    #[test]
    fn the_product_hash_spelling_is_stable() {
        // Hard-coded so a field rename, a serialiser change or a hash tweak
        // cannot silently re-address every stored product.
        let product = product(Path::new("/media/red.mp4"), 1234, 1_700_000_000, 42);
        assert_eq!(product.hash(), "a1-f51a8f2781c8363e");
        assert_eq!(
            product.canonical_bytes(),
            serde_json::to_vec(&product).unwrap()
        );
        assert!(
            std::str::from_utf8(&product.canonical_bytes())
                .unwrap()
                .contains("\"kind\":\"mean_luma\"")
        );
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
    fn a_product_schema_or_sampler_bump_is_incompatible_not_stale() {
        let product = product(Path::new("/media/red.mp4"), 1, 2, 3);
        assert!(product.is_compatible(1));
        assert!(!product.is_compatible(2), "SAMPLE_VERSION moved");

        let mut future = product.clone();
        future.version = PRODUCT_VERSION + 1;
        assert!(!future.is_compatible(1));
        let error = future.validate().unwrap_err().to_string();
        assert!(error.contains("unsupported product version"), "{error}");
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

    fn subject_product() -> AnalysisProduct {
        AnalysisProduct {
            version: PRODUCT_VERSION,
            analyzer: AnalyzerInfo {
                name: "test-detector".to_string(),
                version: 1,
            },
            sample: ProductSample {
                version: SAMPLE_VERSION,
                key: "0123456789abcdef".to_string(),
                params: "fedcba9876543210".to_string(),
                source: SourceSignature {
                    source: "/media/a.mp4".to_string(),
                    source_arg: "/media/a.mp4".to_string(),
                    source_size: 1,
                    source_mtime_secs: 2,
                    source_mtime_nanos: 3,
                },
            },
            result: ProductResult::SubjectBoxes {
                grid: SampleGrid {
                    start: s(0),
                    fps: s(30),
                    width: 64,
                    height: 36,
                },
                labels: vec!["face".to_string()],
                floor_milli: 0,
                frames: vec![FrameBoxes {
                    index: 0,
                    boxes: vec![DetectedBox {
                        subject: SubjectKey {
                            label: "face".to_string(),
                            id: Some("spk-2".to_string()),
                        },
                        rect: BoxRect {
                            x: 312_500,
                            y: 333_333,
                            w: 125_000,
                            h: 166_667,
                        },
                        confidence_milli: 940,
                    }],
                }],
            },
        }
    }

    #[test]
    fn subject_boxes_validate_their_grid_order_and_bounds() {
        let product = subject_product();
        product.validate().expect("the fixture is valid");
        assert!(product.is_compatible(SAMPLE_VERSION));
        assert!(!product.is_compatible(SAMPLE_VERSION - 1));

        let invalid = |mutate: &dyn Fn(&mut AnalysisProduct), what: &str| {
            let mut product = subject_product();
            mutate(&mut product);
            assert!(product.validate().is_err(), "{what}");
        };
        invalid(
            &|product| {
                let ProductResult::SubjectBoxes { grid, .. } = &mut product.result else {
                    panic!("subject fixture")
                };
                grid.fps = s(0);
            },
            "zero fps",
        );
        invalid(
            &|product| {
                let ProductResult::SubjectBoxes { labels, .. } = &mut product.result else {
                    panic!("subject fixture")
                };
                labels.clear();
            },
            "no labels",
        );
        invalid(
            &|product| {
                let ProductResult::SubjectBoxes { labels, .. } = &mut product.result else {
                    panic!("subject fixture")
                };
                labels.insert(0, "zebra".to_string());
            },
            "labels not sorted",
        );
        invalid(
            &|product| {
                let ProductResult::SubjectBoxes { frames, .. } = &mut product.result else {
                    panic!("subject fixture")
                };
                frames[0].index = 2;
            },
            "frame index mismatch",
        );
        invalid(
            &|product| {
                let ProductResult::SubjectBoxes { frames, .. } = &mut product.result else {
                    panic!("subject fixture")
                };
                frames[0].boxes[0].rect.w = 0;
            },
            "zero-side box",
        );
        invalid(
            &|product| {
                let ProductResult::SubjectBoxes { frames, .. } = &mut product.result else {
                    panic!("subject fixture")
                };
                frames[0].boxes[0].rect.x = 900_000;
                frames[0].boxes[0].rect.w = 200_000;
            },
            "box leaves the picture",
        );
        invalid(
            &|product| {
                let ProductResult::SubjectBoxes { frames, .. } = &mut product.result else {
                    panic!("subject fixture")
                };
                frames[0].boxes[0].confidence_milli = 1001;
            },
            "confidence above 1000",
        );
        invalid(
            &|product| {
                let ProductResult::SubjectBoxes { frames, .. } = &mut product.result else {
                    panic!("subject fixture")
                };
                frames[0].boxes.push(DetectedBox {
                    subject: SubjectKey {
                        label: "face".to_string(),
                        id: None,
                    },
                    rect: BoxRect {
                        x: 0,
                        y: 0,
                        w: 1,
                        h: 1,
                    },
                    confidence_milli: 1000,
                });
            },
            "boxes not in canonical order",
        );
    }

    #[test]
    fn the_sample_grid_index_is_an_exact_rational_floor() {
        let grid = SampleGrid {
            start: s(0),
            fps: Seconds::new(30_000, 1001),
            width: 64,
            height: 36,
        };
        assert_eq!(grid.index_at(s(0)), Some(0));
        let frame_one = Seconds::new(1001, 30_000);
        assert_eq!(grid.index_at(frame_one), Some(1));
        // Just after the boundary is the next frame; just before it is not.
        let before = frame_one - Seconds::new(1, 1_000_000);
        assert_eq!(grid.index_at(before), Some(0));
        let after = frame_one + Seconds::new(1, 1_000_000);
        assert_eq!(grid.index_at(after), Some(1));
        assert_eq!(grid.index_at(-Seconds::from_integer(1)), None);
        let late = SampleGrid {
            start: s(10),
            ..grid
        };
        assert_eq!(late.index_at(s(9)), None);
        assert_eq!(late.index_at(s(10)), Some(0));
    }

    #[test]
    fn sorting_detected_boxes_matches_the_validation_order() {
        let mut boxes = vec![
            DetectedBox {
                subject: SubjectKey {
                    label: "person".to_string(),
                    id: None,
                },
                rect: BoxRect {
                    x: 0,
                    y: 0,
                    w: 10,
                    h: 10,
                },
                confidence_milli: 900,
            },
            DetectedBox {
                subject: SubjectKey {
                    label: "face".to_string(),
                    id: Some("b".to_string()),
                },
                rect: BoxRect {
                    x: 20,
                    y: 20,
                    w: 10,
                    h: 10,
                },
                confidence_milli: 800,
            },
            DetectedBox {
                subject: SubjectKey {
                    label: "face".to_string(),
                    id: Some("a".to_string()),
                },
                rect: BoxRect {
                    x: 30,
                    y: 30,
                    w: 10,
                    h: 10,
                },
                confidence_milli: 1000,
            },
        ];
        sort_detected_boxes(&mut boxes);
        let keys: Vec<_> = boxes
            .iter()
            .map(|b| (b.subject.label.as_str(), b.subject.id.as_deref()))
            .collect();
        assert_eq!(
            keys,
            [("face", Some("a")), ("face", Some("b")), ("person", None)]
        );
    }

    #[test]
    fn product_validation_refuses_impossible_results() {
        let dir = tempfile::tempdir().unwrap();
        let mut bad = product_in(dir.path());
        bad.analyzer.name.clear();
        assert!(bad.validate().is_err());

        let mut bad = product_in(dir.path());
        bad.sample.key = "not-hex".to_string();
        assert!(bad.validate().is_err());

        let mut bad = product_in(dir.path());
        bad.sample.source.source_arg = "relative.mp4".to_string();
        assert!(bad.validate().is_err());

        let mut bad = product_in(dir.path());
        let ProductResult::MeanLuma { luma_milli } = &mut bad.result else {
            panic!("the fixture is mean luma")
        };
        luma_milli.clear();
        assert!(bad.validate().is_err());

        let mut bad = product_in(dir.path());
        let ProductResult::MeanLuma { luma_milli } = &mut bad.result else {
            panic!("the fixture is mean luma")
        };
        luma_milli[0] = 255_001;
        assert!(bad.validate().is_err());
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
    fn audio_levels_validation_refuses_non_tiling_windows_and_bad_levels() {
        let dir = tempfile::tempdir().unwrap();
        let product = audio_product(dir.path());
        product.validate().expect("the fixture is valid");

        let mutate = |change: &dyn Fn(&mut ProductResult)| {
            let mut bad = product.clone();
            change(&mut bad.result);
            bad.validate().unwrap_err().to_string()
        };

        let error = mutate(&|result| {
            let ProductResult::AudioLevels { windows, .. } = result else {
                panic!("audio")
            };
            windows[0].start = 1;
        });
        assert!(error.contains("starts at sample"), "{error}");

        let error = mutate(&|result| {
            let ProductResult::AudioLevels { windows, .. } = result else {
                panic!("audio")
            };
            windows[1].start = 3;
        });
        assert!(error.contains("previous one ended"), "{error}");

        let error = mutate(&|result| {
            let ProductResult::AudioLevels { window_samples, .. } = result else {
                panic!("audio")
            };
            *window_samples = 0;
        });
        assert!(error.contains("zero samples"), "{error}");

        let error = mutate(&|result| {
            let ProductResult::AudioLevels { windows, .. } = result else {
                panic!("audio")
            };
            windows[0].samples = 1;
        });
        assert!(error.contains("not last"), "{error}");

        let error = mutate(&|result| {
            let ProductResult::AudioLevels { windows, .. } = result else {
                panic!("audio")
            };
            windows[0].rms_millionths = 600_000;
        });
        assert!(error.contains("above peak"), "{error}");

        let error = mutate(&|result| {
            let ProductResult::AudioLevels { windows, .. } = result else {
                panic!("audio")
            };
            windows[0].peak_millionths = 1_000_001;
        });
        assert!(error.contains("outside"), "{error}");

        let error = mutate(&|result| {
            let ProductResult::AudioLevels { windows, .. } = result else {
                panic!("audio")
            };
            windows.clear();
        });
        assert!(error.contains("no audio windows"), "{error}");

        let error = mutate(&|result| {
            let ProductResult::AudioLevels { start, .. } = result else {
                panic!("audio")
            };
            *start = s(-1);
        });
        assert!(error.contains("before zero"), "{error}");
    }
}
