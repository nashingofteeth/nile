//! The analyzer child end to end over packed frames and PCM.

use super::*;

/// The analyzer trusts `meta` for shape but re-derives the times and
/// indices from the request: a sample from another clock is refused.
#[test]
fn the_analyzer_cross_checks_times_and_indices() {
    let dir = tempfile::tempdir().unwrap();
    let stage = dir.path().join("stage");
    std::fs::create_dir(&stage).unwrap();
    let data = dir.path().join("sample.raw");
    // Two 1×1 frames: black, white.
    std::fs::write(&data, [0, 0, 0, 255, 255, 255]).unwrap();
    let meta_path = dir.path().join("sample.json");
    let write_meta = |times: Vec<Seconds>, indices: Option<Vec<u64>>| {
        let meta = SampleMeta {
            version: SAMPLE_VERSION,
            params: "fedcba9876543210".to_string(),
            source: "/media/x.mp4".to_string(),
            source_arg: "/media/x.mp4".to_string(),
            source_size: 1,
            source_mtime_secs: 2,
            source_mtime_nanos: 3,
            key: "0123456789abcdef".to_string(),
            bytes: 6,
            data: SampleData::Frames {
                width: 1,
                height: 1,
                frames: 2,
                times,
                indices,
            },
        };
        std::fs::write(&meta_path, serde_json::to_vec(&meta).unwrap()).unwrap();
    };
    let request = |indices: Option<Vec<u64>>| AnalyzeRequest {
        _id: 2,
        _method: "analyze".to_string(),
        input: InputRefOwned {
            kind: "frames".to_string(),
            sample: "0123456789abcdef".to_string(),
            data: data.display().to_string(),
            meta: meta_path.display().to_string(),
        },
        request: RequestIn {
            mode: if indices.is_some() {
                "indices".to_string()
            } else {
                "grid".to_string()
            },
            start: indices.is_none().then(|| "0/1".to_string()),
            duration: indices.is_none().then(|| "2/1".to_string()),
            fps: indices.is_none().then(|| "1/1".to_string()),
            rate: indices.as_ref().map(|_| "1/1".to_string()),
            indices,
            width: Some(1),
            height: Some(1),
            sample_rate: None,
            channels: None,
        },
        task: TaskIn {
            kind: "mean_luma".to_string(),
            labels: None,
            floor_milli: None,
            window_samples: None,
            task: None,
            params: None,
        },
        stage: stage.display().to_string(),
        limits: LimitsIn {
            max_product_bytes: DEFAULT_MAX_PRODUCT_BYTES,
        },
    };

    write_meta(
        vec![Seconds::from_integer(0), Seconds::from_integer(1)],
        None,
    );
    let product = analyze_request(&request(None)).unwrap();
    assert_eq!(
        product.result,
        ProductResult::MeanLuma {
            luma_milli: vec![0, 255_000]
        }
    );

    // The request must name the entry it was handed.
    let mut wrong_sample = request(None);
    wrong_sample.input.sample = "ffffffffffffffff".to_string();
    let error = analyze_request(&wrong_sample).unwrap_err();
    assert!(matches!(error, SidecarError::CorruptInput(_)), "{error:?}");
    assert!(error.to_string().contains("request names"), "{error}");

    // The payload length is recomputed from metadata, never trusted.
    let mut meta_value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&meta_path).unwrap()).unwrap();
    meta_value["bytes"] = serde_json::Value::from(5);
    std::fs::write(&meta_path, serde_json::to_vec(&meta_value).unwrap()).unwrap();
    let error = analyze_request(&request(None)).unwrap_err();
    assert!(matches!(error, SidecarError::CorruptInput(_)), "{error:?}");
    assert!(error.to_string().contains("bytes"), "{error}");

    // The analyzer request must agree with metadata shape and bytes.
    let mut meta_value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&meta_path).unwrap()).unwrap();
    meta_value["width"] = serde_json::Value::from(2);
    std::fs::write(&meta_path, serde_json::to_vec(&meta_value).unwrap()).unwrap();
    assert!(matches!(
        analyze_request(&request(None)).unwrap_err(),
        SidecarError::CorruptInput(_)
    ));
    let mut meta_value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&meta_path).unwrap()).unwrap();
    meta_value["width"] = serde_json::Value::from(1);
    meta_value["frames"] = serde_json::Value::from(3);
    meta_value["times"] = serde_json::json!(["0/1", "1/1", "2/1"]);
    std::fs::write(&meta_path, serde_json::to_vec(&meta_value).unwrap()).unwrap();
    assert!(matches!(
        analyze_request(&request(None)).unwrap_err(),
        SidecarError::CorruptInput(_)
    ));
    write_meta(
        vec![Seconds::from_integer(0), Seconds::from_integer(1)],
        None,
    );
    let mut tiny = request(None);
    tiny.limits.max_product_bytes = 1;
    let error = analyze_request(&tiny).unwrap_err();
    assert!(matches!(error, SidecarError::Product(_)), "{error:?}");
    assert!(error.to_string().contains("limit"), "{error}");

    // A recorded time that the request does not derive is corrupt input.
    write_meta(
        vec![Seconds::from_integer(0), Seconds::from_integer(2)],
        None,
    );
    let error = analyze_request(&request(None)).unwrap_err();
    assert!(matches!(error, SidecarError::CorruptInput(_)), "{error:?}");
    assert!(error.to_string().contains("times"), "{error}");

    // An index request with matching metadata works, and one missing an
    // index is refused rather than read as a shorter sample.
    write_meta(
        vec![Seconds::from_integer(0), Seconds::from_integer(1)],
        Some(vec![0, 1]),
    );
    assert!(analyze_request(&request(Some(vec![0, 1]))).is_ok());
    assert!(analyze_request(&request(Some(vec![0, 2]))).is_err());
    write_meta(
        vec![Seconds::from_integer(0), Seconds::from_integer(1)],
        None,
    );
    let error = analyze_request(&request(Some(vec![0, 1]))).unwrap_err();
    assert!(matches!(error, SidecarError::CorruptInput(_)), "{error:?}");
}

/// The audio branch reads the same metadata envelope, cross-checks its
/// rate/channels/count against the request, and tiles the packed s16le.
#[test]
fn the_analyzer_computes_audio_levels_from_packed_pcm() {
    let dir = tempfile::tempdir().unwrap();
    let stage = dir.path().join("stage");
    std::fs::create_dir(&stage).unwrap();
    let data = dir.path().join("tone.raw");
    let pcm: Vec<u8> = [16384_i16, -16384, 0, 0, 8192]
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    std::fs::write(&data, &pcm).unwrap();
    let meta_path = dir.path().join("tone.json");
    let meta = SampleMeta {
        version: SAMPLE_VERSION,
        params: "fedcba9876543210".to_string(),
        source: "/media/tone.wav".to_string(),
        source_arg: "/media/tone.wav".to_string(),
        source_size: 1,
        source_mtime_secs: 2,
        source_mtime_nanos: 3,
        key: "0123456789abcdef".to_string(),
        bytes: pcm.len() as u64,
        data: SampleData::Audio {
            sample_rate: 5,
            channels: 1,
            samples: 5,
        },
    };
    std::fs::write(&meta_path, serde_json::to_vec(&meta).unwrap()).unwrap();
    let request = AnalyzeRequest {
        _id: 2,
        _method: "analyze".to_string(),
        input: InputRefOwned {
            kind: "audio".to_string(),
            sample: "0123456789abcdef".to_string(),
            data: data.display().to_string(),
            meta: meta_path.display().to_string(),
        },
        request: RequestIn {
            mode: "audio".to_string(),
            start: Some("0/1".to_string()),
            duration: Some("1/1".to_string()),
            fps: None,
            rate: None,
            indices: None,
            width: None,
            height: None,
            sample_rate: Some(5),
            channels: Some(1),
        },
        task: TaskIn {
            kind: "audio_levels".to_string(),
            labels: None,
            floor_milli: None,
            window_samples: Some(2),
            task: None,
            params: None,
        },
        stage: stage.display().to_string(),
        limits: LimitsIn {
            max_product_bytes: DEFAULT_MAX_PRODUCT_BYTES,
        },
    };
    let product = analyze_request(&request).expect("audio levels");
    let ProductResult::AudioLevels {
        start,
        sample_rate,
        channels,
        window_samples,
        windows,
    } = &product.result
    else {
        panic!("audio levels");
    };
    assert_eq!(*start, Seconds::from_integer(0));
    assert_eq!((*sample_rate, *channels, *window_samples), (5, 1, 2));
    let shape: Vec<(u64, u64, u32, u32)> = windows
        .iter()
        .map(|window| {
            (
                window.start,
                window.samples,
                window.rms_millionths,
                window.peak_millionths,
            )
        })
        .collect();
    assert_eq!(
        shape,
        [
            (0, 2, 500_000, 500_000),
            (2, 2, 0, 0),
            (4, 1, 250_000, 250_000),
        ]
    );

    // The metadata rate/channels and packed count must agree with the request.
    let valid_meta: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&meta_path).unwrap()).unwrap();
    for (field, value) in [
        ("sample_rate", serde_json::Value::from(6)),
        ("channels", serde_json::Value::from(2)),
        ("samples", serde_json::Value::from(6)),
    ] {
        let mut wrong = valid_meta.clone();
        wrong[field] = value;
        std::fs::write(&meta_path, serde_json::to_vec(&wrong).unwrap()).unwrap();
        assert!(
            matches!(
                analyze_request(&request).unwrap_err(),
                SidecarError::CorruptInput(_)
            ),
            "{field} mismatch"
        );
    }
    std::fs::write(&meta_path, serde_json::to_vec(&valid_meta).unwrap()).unwrap();

    // A payload that does not match its metadata is corrupt input.
    std::fs::write(&data, &pcm[..pcm.len() - 2]).unwrap();
    let error = analyze_request(&request).unwrap_err();
    assert!(matches!(error, SidecarError::CorruptInput(_)), "{error:?}");
}

/// The deterministic external double: the one boundary test that proves an
/// analyzer-defined task can answer with an `external` product. A real task is
/// an external executable; this child is the test double for the contract.
#[test]
fn the_analyzer_answers_an_external_task_with_an_echo_payload() {
    let dir = tempfile::tempdir().unwrap();
    let stage = dir.path().join("stage");
    std::fs::create_dir(&stage).unwrap();
    let data = dir.path().join("sample.raw");
    // Two 2×1 frames.
    std::fs::write(&data, [0; 12]).unwrap();
    let meta_path = dir.path().join("sample.json");
    let meta = SampleMeta {
        version: SAMPLE_VERSION,
        params: "fedcba9876543210".to_string(),
        source: "/media/x.mp4".to_string(),
        source_arg: "/media/x.mp4".to_string(),
        source_size: 1,
        source_mtime_secs: 2,
        source_mtime_nanos: 3,
        key: "0123456789abcdef".to_string(),
        bytes: 12,
        data: SampleData::Frames {
            width: 2,
            height: 1,
            frames: 2,
            times: vec![Seconds::from_integer(0), Seconds::new(1, 2)],
            indices: None,
        },
    };
    std::fs::write(&meta_path, serde_json::to_vec(&meta).unwrap()).unwrap();
    let request = |window_samples| AnalyzeRequest {
        _id: 2,
        _method: "analyze".to_string(),
        input: InputRefOwned {
            kind: "frames".to_string(),
            sample: "0123456789abcdef".to_string(),
            data: data.display().to_string(),
            meta: meta_path.display().to_string(),
        },
        request: RequestIn {
            mode: "grid".to_string(),
            start: Some("0/1".to_string()),
            duration: Some("1/1".to_string()),
            fps: Some("2/1".to_string()),
            rate: None,
            indices: None,
            width: Some(2),
            height: Some(1),
            sample_rate: None,
            channels: None,
        },
        task: TaskIn {
            kind: "external".to_string(),
            labels: None,
            floor_milli: None,
            window_samples,
            task: Some("clip.frame_stats".to_string()),
            params: Some(serde_json::json!({"min": 1})),
        },
        stage: stage.display().to_string(),
        limits: LimitsIn {
            max_product_bytes: DEFAULT_MAX_PRODUCT_BYTES,
        },
    };

    let product = analyze_request(&request(None)).expect("external product");
    let ProductResult::External { schema, data } = &product.result else {
        panic!("an external result");
    };
    assert_eq!(schema, "clip.frame_stats");
    assert_eq!(
        data,
        &serde_json::json!({
            "frames": 2,
            "width": 2,
            "height": 1,
            "params": {"min": 1}
        })
    );
    // The product landed in the staging directory and re-validates.
    let staged = stage.join(PRODUCT_FILE);
    let written: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&staged).unwrap()).unwrap();
    assert_eq!(written["result"]["kind"], "external");
    assert_eq!(written["result"]["schema"], "clip.frame_stats");

    // A frame task cannot carry an audio window.
    let error = analyze_request(&request(Some(4_800))).unwrap_err();
    assert!(matches!(error, SidecarError::BadRequest(_)), "{error:?}");
}
