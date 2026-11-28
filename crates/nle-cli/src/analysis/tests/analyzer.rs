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
            id: 2,
            method: "analyze".to_string(),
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
            id: 2,
            method: "analyze".to_string(),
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

        // A payload that does not match its metadata is corrupt input.
        std::fs::write(&data, &pcm[..pcm.len() - 2]).unwrap();
        let error = analyze_request(&request).unwrap_err();
        assert!(matches!(error, SidecarError::CorruptInput(_)), "{error:?}");
    }

