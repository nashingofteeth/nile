use super::*;

#[test]
fn samples_in_floors_exactly_and_the_cap_is_shared() {
    // 1001/30000 s × 48 kHz = 1601.6 samples, floored to 1601.
    assert_eq!(samples_in(Seconds::new(1001, 30000), 48_000), 1601);
    assert_eq!(samples_in(Seconds::from_integer(0), 48_000), 0);
    assert_eq!(samples_in(Seconds::new(-1, 1), 48_000), 0);
    assert_eq!(
        MAX_SAMPLE_BYTES,
        256 * 1024 * 1024,
        "the sampler cap is one 256 MiB payload"
    );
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

    let error = mutate(&|result| {
        let ProductResult::AudioLevels { sample_rate, .. } = result else {
            panic!("audio")
        };
        *sample_rate = 0;
    });
    assert!(error.contains("zero sample rate"), "{error}");

    let error = mutate(&|result| {
        let ProductResult::AudioLevels { channels, .. } = result else {
            panic!("audio")
        };
        *channels = 0;
    });
    assert!(error.contains("zero channels"), "{error}");

    let error = mutate(&|result| {
        let ProductResult::AudioLevels { windows, .. } = result else {
            panic!("audio")
        };
        windows[0].samples = 0;
    });
    assert!(error.contains("empty"), "{error}");

    let error = mutate(&|result| {
        let ProductResult::AudioLevels { windows, .. } = result else {
            panic!("audio")
        };
        windows[0].samples = 3;
    });
    assert!(error.contains("window length"), "{error}");
}
