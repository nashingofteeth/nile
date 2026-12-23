use super::*;
use crate::analysis::{
    AnalysisProduct, AnalyzerInfo, AudioWindowLevel, PRODUCT_VERSION, ProductResult, ProductSample,
    ProductStore, SAMPLE_VERSION, SourceSignature,
};
use crate::timeline::{Clip, Segment, Track, TrackKind};
use std::path::PathBuf;

fn s(n: i64) -> Seconds {
    Seconds::from_integer(n)
}

fn project() -> Project {
    let mut p = Project::new();
    p.fps = Some(s(30));
    p.add_asset(
        "/media/a.mp4".into(),
        crate::testing::Probe::new().duration("10").audio().build(),
    )
    .unwrap();
    p.timeline.tracks = vec![
        Track {
            kind: TrackKind::Video,
            muted: false,
            sync: true,
            segments: vec![Segment::Clip(Clip::new(1, 1, s(0), s(4)))],
        },
        Track {
            kind: TrackKind::Audio,
            muted: false,
            sync: true,
            segments: vec![Segment::Clip(Clip::new(2, 1, s(0), s(4)))],
        },
    ];
    p
}

fn sample() -> ProductSample {
    ProductSample {
        version: SAMPLE_VERSION,
        key: "0000000000000000".into(),
        params: "0000000000000000".into(),
        source: SourceSignature {
            source: "/media/a.mp4".into(),
            source_arg: "/media/a.mp4".into(),
            source_size: 1,
            source_mtime_secs: 1,
            source_mtime_nanos: 0,
        },
    }
}

fn audio_product() -> AnalysisProduct {
    let windows = vec![
        AudioWindowLevel {
            start: 0,
            samples: 10,
            rms_millionths: 100,
            peak_millionths: 500,
        },
        AudioWindowLevel {
            start: 10,
            samples: 10,
            rms_millionths: 200,
            peak_millionths: 300,
        },
        AudioWindowLevel {
            start: 20,
            samples: 10,
            rms_millionths: 0,
            peak_millionths: 0,
        },
        AudioWindowLevel {
            start: 30,
            samples: 10,
            rms_millionths: 300,
            peak_millionths: 700,
        },
    ];
    AnalysisProduct {
        version: PRODUCT_VERSION,
        analyzer: AnalyzerInfo {
            name: "audio-levels".into(),
            version: 1,
        },
        sample: sample(),
        result: ProductResult::AudioLevels {
            start: s(0),
            sample_rate: 10,
            channels: 1,
            window_samples: 10,
            windows,
        },
    }
}

fn stored_audio() -> (tempfile::TempDir, PathBuf, AnalysisStores, String) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.json");
    let product = audio_product();
    let hash = ProductStore::at(&path).import(&product).unwrap();
    (dir, path.clone(), AnalysisStores::at(&path), hash)
}

#[test]
fn catalog_lists_policy_and_existing_checks() {
    let entries = catalog();
    let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
    for expected in [
        "clamp_invariants",
        "sync",
        "duration",
        "audio_levels",
        "cam",
        "crop_stable",
        "work_in_frame",
        "subject_in_frame",
        "words_complete",
        "absent",
        "no_sliver",
    ] {
        assert!(names.contains(&expected), "missing {expected}: {names:?}");
    }
    assert_eq!(CATALOG_VERSION, 1);
    for entry in &entries {
        if matches!(
            entry.name.as_str(),
            "clamp_invariants" | "sync" | "duration" | "audio_levels"
        ) {
            assert_eq!(entry.kind, CatalogKind::Standalone, "{}", entry.name);
        } else {
            assert_eq!(entry.kind, CatalogKind::ExistingCheck, "{}", entry.name);
            assert_eq!(entry.name, entry.maps_to);
        }
    }
}

#[test]
fn clamp_and_sync_checks_are_deterministic() {
    let p = project();
    let analysis = AnalysisStores::empty();
    let clamp = CatalogCheck::ClampInvariants;
    assert_eq!(
        evaluate_catalog(&p, None, &clamp, &analysis)
            .unwrap()
            .result,
        CheckResult::Pass
    );
    let mut broken = p.clone();
    broken.active_sequence_mut().playhead = s(99);
    let fail = evaluate_catalog(&broken, None, &clamp, &analysis).unwrap();
    assert_eq!(fail.result, CheckResult::Fail);
    assert!(fail.detail.unwrap().contains("invariant failed"));

    let sync = CatalogCheck::Sync;
    let pass = evaluate_catalog(&p, None, &sync, &analysis).unwrap();
    assert_eq!(pass.result, CheckResult::Pass);
    assert!(pass.detail.unwrap().contains("1 synced track"));

    let mut mismatch = p.clone();
    mismatch.timeline.tracks[1].segments = vec![Segment::Clip(Clip::new(2, 1, s(0), s(3)))];
    let fail = evaluate_catalog(&mismatch, None, &sync, &analysis).unwrap();
    assert_eq!(fail.result, CheckResult::Fail);
    assert!(fail.detail.unwrap().contains("track 1 ends 3s"));

    mismatch.timeline.tracks[1].sync = false;
    let pass = evaluate_catalog(&mismatch, None, &sync, &analysis).unwrap();
    assert_eq!(pass.result, CheckResult::Pass, "sync-off follower ignored");
    assert!(evaluate_catalog(&p, Some(99), &sync, &analysis).is_err());
}

#[test]
fn duration_check_bounds_and_validates() {
    let p = project();
    let analysis = AnalysisStores::empty();
    let pass = CatalogCheck::Duration {
        min: Some(s(2)),
        max: Some(s(4)),
    };
    assert_eq!(
        evaluate_catalog(&p, None, &pass, &analysis).unwrap().result,
        CheckResult::Pass
    );
    let below = CatalogCheck::Duration {
        min: Some(s(5)),
        max: None,
    };
    let fail = evaluate_catalog(&p, None, &below, &analysis).unwrap();
    assert_eq!(fail.result, CheckResult::Fail);
    assert!(fail.detail.unwrap().contains("below min 5s"));
    let above = CatalogCheck::Duration {
        min: None,
        max: Some(s(3)),
    };
    assert_eq!(
        evaluate_catalog(&p, None, &above, &analysis)
            .unwrap()
            .result,
        CheckResult::Fail
    );
    for bad in [
        CatalogCheck::Duration {
            min: None,
            max: None,
        },
        CatalogCheck::Duration {
            min: Some(s(5)),
            max: Some(s(2)),
        },
        CatalogCheck::Duration {
            min: Some(s(-1)),
            max: None,
        },
    ] {
        assert!(bad.validate().is_err(), "{bad:?}");
    }
}

#[test]
fn audio_levels_check_reads_products_and_reports_unverifiable() {
    let (_dir, _path, analysis, hash) = stored_audio();
    let p = project();
    let pass = CatalogCheck::AudioLevels {
        product: hash.clone(),
        start: None,
        duration: None,
        min_rms_millionths: Some(0),
        max_rms_millionths: Some(300),
        min_peak_millionths: Some(0),
        max_peak_millionths: Some(700),
    };
    let verdict = evaluate_catalog(&p, None, &pass, &analysis).unwrap();
    assert_eq!(verdict.result, CheckResult::Pass, "{verdict:?}");
    assert!(verdict.detail.unwrap().contains("4 window(s)"));

    let fail = CatalogCheck::AudioLevels {
        product: hash.clone(),
        start: None,
        duration: None,
        min_rms_millionths: Some(250),
        max_rms_millionths: None,
        min_peak_millionths: None,
        max_peak_millionths: None,
    };
    let verdict = evaluate_catalog(&p, None, &fail, &analysis).unwrap();
    assert_eq!(verdict.result, CheckResult::Fail);
    assert!(verdict.detail.unwrap().contains("rms 100 < 250"));

    let windowed = CatalogCheck::AudioLevels {
        product: hash.clone(),
        start: Some(s(3)),
        duration: Some(s(1)),
        min_rms_millionths: Some(250),
        max_rms_millionths: Some(350),
        min_peak_millionths: None,
        max_peak_millionths: None,
    };
    assert_eq!(
        evaluate_catalog(&p, None, &windowed, &analysis)
            .unwrap()
            .result,
        CheckResult::Pass,
        "only the selected window is checked"
    );

    let missing = CatalogCheck::AudioLevels {
        product: "a1-0000000000000000".into(),
        start: None,
        duration: None,
        min_rms_millionths: Some(0),
        max_rms_millionths: None,
        min_peak_millionths: None,
        max_peak_millionths: None,
    };
    assert_eq!(
        evaluate_catalog(&p, None, &missing, &analysis)
            .unwrap()
            .result,
        CheckResult::Unverifiable
    );

    for bad in [
        CatalogCheck::AudioLevels {
            product: "bad".into(),
            start: None,
            duration: None,
            min_rms_millionths: Some(0),
            max_rms_millionths: None,
            min_peak_millionths: None,
            max_peak_millionths: None,
        },
        CatalogCheck::AudioLevels {
            product: hash.clone(),
            start: None,
            duration: None,
            min_rms_millionths: None,
            max_rms_millionths: None,
            min_peak_millionths: None,
            max_peak_millionths: None,
        },
        CatalogCheck::AudioLevels {
            product: hash.clone(),
            start: None,
            duration: None,
            min_rms_millionths: Some(300),
            max_rms_millionths: Some(200),
            min_peak_millionths: None,
            max_peak_millionths: None,
        },
        CatalogCheck::AudioLevels {
            product: hash.clone(),
            start: None,
            duration: Some(Seconds::from_integer(7200)),
            min_rms_millionths: Some(0),
            max_rms_millionths: None,
            min_peak_millionths: None,
            max_peak_millionths: None,
        },
    ] {
        assert!(bad.validate().is_err(), "{bad:?}");
    }
}

#[test]
fn audio_levels_wrong_kind_is_unverifiable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.json");
    let wrong = AnalysisProduct {
        version: PRODUCT_VERSION,
        analyzer: AnalyzerInfo {
            name: "mean-luma".into(),
            version: 1,
        },
        sample: sample(),
        result: ProductResult::MeanLuma {
            luma_milli: vec![1, 2],
        },
    };
    let hash = ProductStore::at(&path).import(&wrong).unwrap();
    let analysis = AnalysisStores::at(&path);
    let check = CatalogCheck::AudioLevels {
        product: hash,
        start: None,
        duration: None,
        min_rms_millionths: Some(0),
        max_rms_millionths: None,
        min_peak_millionths: None,
        max_peak_millionths: None,
    };
    let verdict = evaluate_catalog(&project(), None, &check, &analysis).unwrap();
    assert_eq!(verdict.result, CheckResult::Unverifiable);
    assert!(verdict.detail.unwrap().contains("not audio_levels"));
}

#[test]
fn audio_levels_check_respects_record_cap() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.json");
    let root = ProductStore::at(&path).dir().unwrap().to_path_buf();
    std::fs::create_dir_all(&root).unwrap();
    let oversized = root.join("a1-0000000000000001");
    let file = std::fs::File::create(&oversized).unwrap();
    file.set_len(MAX_CATALOG_PRODUCT_BYTES + 1).unwrap();
    let analysis = AnalysisStores::at(&path);
    let check = CatalogCheck::AudioLevels {
        product: "a1-0000000000000001".into(),
        start: None,
        duration: None,
        min_rms_millionths: Some(0),
        max_rms_millionths: None,
        min_peak_millionths: None,
        max_peak_millionths: None,
    };
    let verdict = evaluate_catalog(&project(), None, &check, &analysis).unwrap();
    assert_eq!(verdict.result, CheckResult::Unverifiable);
    let detail = verdict.detail.unwrap();
    assert!(detail.contains("audio product unavailable"), "{detail}");
    assert!(detail.contains("limit"), "{detail}");
}
