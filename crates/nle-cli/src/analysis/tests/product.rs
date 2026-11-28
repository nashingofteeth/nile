//! Product shape validation against the packed sample metadata.

use super::*;

    #[test]
    fn a_subject_product_must_match_the_sample_grid() {
        let spec = FrameSpec {
            source: PathBuf::from("/media/a.mp4"),
            mode: FrameMode::Grid {
                start: Seconds::from_integer(0),
                duration: Seconds::from_integer(1),
                fps: Seconds::from_integer(5),
            },
            width: 64,
            height: 36,
        };
        let product = AnalysisProduct {
            version: nle_core::analysis::PRODUCT_VERSION,
            analyzer: AnalyzerInfo {
                name: "color-boxes".to_string(),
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
                    start: Seconds::from_integer(0),
                    fps: Seconds::from_integer(5),
                    width: 64,
                    height: 36,
                },
                labels: vec!["red".to_string()],
                floor_milli: 0,
                frames: vec![FrameBoxes {
                    index: 0,
                    boxes: vec![DetectedBox {
                        subject: SubjectKey {
                            label: "red".to_string(),
                            id: None,
                        },
                        rect: BoxRect {
                            x: 0,
                            y: 0,
                            w: 500_000,
                            h: 500_000,
                        },
                        confidence_milli: 1000,
                    }],
                }],
            },
        };
        let data = SampleData::Frames {
            width: 64,
            height: 36,
            frames: 1,
            times: vec![Seconds::from_integer(0)],
            indices: None,
        };
        let task = Task::SubjectBoxes {
            labels: vec!["red".to_string()],
            floor_milli: 0,
        };
        require_result_shape(&product, &data, SampleRequest::Frames(&spec), &task)
            .expect("matching grid");

        let mut wrong = product.clone();
        if let ProductResult::SubjectBoxes { grid, .. } = &mut wrong.result {
            grid.fps = Seconds::from_integer(6);
        }
        let error =
            require_result_shape(&wrong, &data, SampleRequest::Frames(&spec), &task).unwrap_err();
        assert!(matches!(error, SidecarError::Product(_)), "{error:?}");

        let mut extra = product.clone();
        if let ProductResult::SubjectBoxes { frames, .. } = &mut extra.result {
            frames.push(FrameBoxes {
                index: 1,
                boxes: Vec::new(),
            });
        }
        let error =
            require_result_shape(&extra, &data, SampleRequest::Frames(&spec), &task).unwrap_err();
        assert!(matches!(error, SidecarError::Product(_)), "{error:?}");
    }

    #[test]
    fn a_product_must_have_one_result_per_packed_frame() {
        let product = AnalysisProduct {
            version: nle_core::analysis::PRODUCT_VERSION,
            analyzer: AnalyzerInfo {
                name: MEAN_LUMA_NAME.to_string(),
                version: MEAN_LUMA_VERSION,
            },
            sample: ProductSample {
                version: SAMPLE_VERSION,
                key: "0123456789abcdef".to_string(),
                params: "fedcba9876543210".to_string(),
                source: SourceSignature {
                    source: "/media/red.mp4".to_string(),
                    source_arg: "/media/red.mp4".to_string(),
                    source_size: 1,
                    source_mtime_secs: 2,
                    source_mtime_nanos: 3,
                },
            },
            result: ProductResult::MeanLuma {
                luma_milli: vec![1, 2],
            },
        };
        let frames = |count: u64| SampleData::Frames {
            width: 32,
            height: 24,
            frames: count,
            times: (0..count)
                .map(|index| Seconds::new(index as i64, 5))
                .collect(),
            indices: None,
        };
        let spec = FrameSpec {
            source: PathBuf::from("/media/red.mp4"),
            mode: FrameMode::Grid {
                start: Seconds::from_integer(0),
                duration: Seconds::from_integer(1),
                fps: Seconds::from_integer(5),
            },
            width: 32,
            height: 24,
        };
        let error = require_result_shape(
            &product,
            &frames(3),
            SampleRequest::Frames(&spec),
            &Task::MeanLuma,
        )
        .unwrap_err();
        assert!(matches!(error, SidecarError::Product(_)), "{error:?}");
        assert!(error.to_string().contains("2 frame results"), "{error}");

        assert!(
            require_result_shape(
                &product,
                &frames(2),
                SampleRequest::Frames(&spec),
                &Task::MeanLuma
            )
            .is_ok()
        );

        let error = require_result_shape(
            &product,
            &SampleData::Audio {
                sample_rate: 48_000,
                channels: 2,
                samples: 2,
            },
            SampleRequest::Frames(&spec),
            &Task::MeanLuma,
        )
        .unwrap_err();
        assert!(matches!(error, SidecarError::Product(_)), "{error:?}");
    }

    #[test]
    fn an_audio_product_must_cover_the_packed_payload() {
        let spec = AudioSpec {
            source: PathBuf::from("/media/tone.wav"),
            start: Seconds::from_integer(0),
            duration: Seconds::from_integer(5),
            sample_rate: 2,
            channels: 1,
        };
        let window = |start, samples| AudioWindowLevel {
            start,
            samples,
            rms_millionths: 0,
            peak_millionths: 0,
        };
        let product = AnalysisProduct {
            version: nle_core::analysis::PRODUCT_VERSION,
            analyzer: AnalyzerInfo {
                name: AUDIO_NAME.to_string(),
                version: AUDIO_VERSION,
            },
            sample: ProductSample {
                version: SAMPLE_VERSION,
                key: "0123456789abcdef".to_string(),
                params: "fedcba9876543210".to_string(),
                source: SourceSignature {
                    source: "/media/tone.wav".to_string(),
                    source_arg: "/media/tone.wav".to_string(),
                    source_size: 1,
                    source_mtime_secs: 2,
                    source_mtime_nanos: 3,
                },
            },
            result: ProductResult::AudioLevels {
                start: Seconds::from_integer(0),
                sample_rate: 2,
                channels: 1,
                window_samples: 2,
                windows: vec![window(0, 2), window(2, 2), window(4, 1)],
            },
        };
        let data = SampleData::Audio {
            sample_rate: 2,
            channels: 1,
            samples: 5,
        };
        let task = Task::AudioLevels { window_samples: 2 };
        require_audio_result(&product, &data, &spec, &task).expect("the windows cover the payload");

        // A truncated result is refused rather than read as a shorter sample.
        let mut short = product.clone();
        if let ProductResult::AudioLevels { windows, .. } = &mut short.result {
            windows.pop();
        }
        let error = require_audio_result(&short, &data, &spec, &task).unwrap_err();
        assert!(error.to_string().contains("covers 4"), "{error}");

        // Metadata cross-checks: rate, channels and the requested window.
        let mut wrong_rate = product.clone();
        if let ProductResult::AudioLevels { sample_rate, .. } = &mut wrong_rate.result {
            *sample_rate = 4;
        }
        let error = require_audio_result(&wrong_rate, &data, &spec, &task).unwrap_err();
        assert!(matches!(error, SidecarError::Product(_)), "{error:?}");

        let error = require_audio_result(
            &product,
            &data,
            &spec,
            &Task::AudioLevels { window_samples: 3 },
        )
        .unwrap_err();
        assert!(error.to_string().contains("window"), "{error}");
    }

