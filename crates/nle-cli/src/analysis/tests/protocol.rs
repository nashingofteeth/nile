//! Control-line parsing and the wire request/task shapes.

use super::wire::{expect_ok, read_response};
use super::*;

#[test]
fn a_malformed_line_is_a_typed_bad_request() {
    let error = parse_control(b"{ not json").unwrap_err();
    assert_eq!(error.id, 0);
    assert!(matches!(error.error, SidecarError::BadRequest(_)));

    let error = parse_control(br#"{"id":2,"method":"analyze"}"#).unwrap_err();
    assert_eq!(error.id, 2);
    assert!(
        matches!(error.error, SidecarError::BadRequest(_)),
        "{error:?}"
    );
    assert!(error.error.to_string().contains("analyze"));

    // Unknown methods and wrong-typed fields are typed refusals, not panics.
    let error = parse_control(br#"{"id":3,"method":"dance"}"#).unwrap_err();
    assert_eq!(error.id, 3);
    assert!(
        matches!(error.error, SidecarError::BadRequest(_)),
        "{error:?}"
    );
    assert!(
        error.error.to_string().contains("unknown method"),
        "{error:?}"
    );
    let error = parse_control(br#"{"id":4,"method":"hello","protocol":"four"}"#).unwrap_err();
    assert_eq!(error.id, 4);
    assert!(
        matches!(error.error, SidecarError::BadRequest(_)),
        "{error:?}"
    );
}

#[test]
fn an_oversized_line_is_refused_without_truncation() {
    let mut reader = Cursor::new(vec![b'a'; 64]);
    let error = read_line_limited(&mut reader, 16).unwrap_err();
    assert!(
        matches!(
            error,
            SidecarError::OversizedLine {
                bytes: 64,
                limit: 16
            }
        ),
        "{error:?}"
    );

    // A line exactly at the cap is allowed.
    let mut reader = Cursor::new(vec![b'a'; 16]);
    let line = read_line_limited(&mut reader, 16).unwrap().unwrap();
    assert_eq!(line.len(), 16);
}

#[test]
fn a_relative_input_or_stage_path_is_refused() {
    let error = require_absolute("relative/sample.raw", "data").unwrap_err();
    assert!(matches!(error, SidecarError::BadRequest(_)), "{error:?}");
    assert!(error.to_string().contains("relative"), "{error}");
    assert!(require_absolute("/abs/sample.raw", "data").is_ok());
}

#[test]
fn the_analyzer_parses_grid_and_index_requests() {
    let grid = FrameRequest::parse(&RequestIn {
        mode: "grid".to_string(),
        start: Some("0/1".to_string()),
        duration: Some("1/2".to_string()),
        fps: Some("2/1".to_string()),
        rate: None,
        indices: None,
        width: Some(32),
        height: Some(24),
        sample_rate: None,
        channels: None,
    })
    .unwrap();
    assert_eq!(grid.mode.frame_count(), 1);
    assert_eq!(grid.mode.time(0), Some(Seconds::from_integer(0)));

    let index = FrameRequest::parse(&RequestIn {
        mode: "indices".to_string(),
        start: None,
        duration: None,
        fps: None,
        rate: Some("30000/1001".to_string()),
        indices: Some(vec![0, 7]),
        width: Some(16),
        height: Some(12),
        sample_rate: None,
        channels: None,
    })
    .unwrap();
    assert_eq!(index.mode.frame_count(), 2);
    assert_eq!(index.mode.time(1), Some(Seconds::new(7 * 1001, 30_000)));
    assert_eq!(index.mode.indices(), Some([0, 7].as_slice()));

    // A mode cannot carry the other mode's fields.
    let error = FrameRequest::parse(&RequestIn {
        mode: "grid".to_string(),
        start: Some("0/1".to_string()),
        duration: Some("1/1".to_string()),
        fps: Some("2/1".to_string()),
        rate: Some("30/1".to_string()),
        indices: None,
        width: Some(4),
        height: Some(4),
        sample_rate: None,
        channels: None,
    })
    .unwrap_err();
    assert!(matches!(error, SidecarError::BadRequest(_)), "{error:?}");

    let error = FrameRequest::parse(&RequestIn {
        mode: "grid".to_string(),
        start: Some("-1/1".to_string()),
        duration: Some("1/2".to_string()),
        fps: Some("2/1".to_string()),
        rate: None,
        indices: None,
        width: Some(32),
        height: Some(24),
        sample_rate: None,
        channels: None,
    })
    .unwrap_err();
    assert!(matches!(error, SidecarError::BadRequest(_)), "{error:?}");
}

#[test]
fn a_task_is_typed_on_the_wire() {
    let value = serde_json::to_value(wire_task(&Task::MeanLuma)).unwrap();
    assert_eq!(value, serde_json::json!({"kind": "mean_luma"}));

    let task = Task::SubjectBoxes {
        labels: vec!["face".to_string()],
        floor_milli: 200,
    };
    let value = serde_json::to_value(wire_task(&task)).unwrap();
    assert_eq!(
        value,
        serde_json::json!({
            "kind": "subject_boxes",
            "labels": ["face"],
            "floor_milli": 200
        })
    );

    let parsed = TaskIn {
        kind: "subject_boxes".to_string(),
        labels: Some(vec!["face".to_string(), "face".to_string()]),
        floor_milli: Some(500),
        window_samples: None,
        task: None,
        params: None,
    }
    .parse()
    .expect("parse");
    assert_eq!(
        parsed,
        Task::SubjectBoxes {
            labels: vec!["face".to_string()],
            floor_milli: 500,
        }
    );

    let audio = Task::AudioLevels {
        window_samples: 4_800,
    };
    assert_eq!(
        serde_json::to_value(wire_task(&audio)).unwrap(),
        serde_json::json!({"kind": "audio_levels", "window_samples": 4800})
    );
    assert_eq!(
        TaskIn {
            kind: "audio_levels".to_string(),
            labels: None,
            floor_milli: None,
            window_samples: Some(4_800),
            task: None,
            params: None,
        }
        .parse()
        .expect("audio task"),
        audio
    );
    // A zero window would produce no product, not an empty one.
    let error = TaskIn {
        kind: "audio_levels".to_string(),
        labels: None,
        floor_milli: None,
        window_samples: Some(0),
        task: None,
        params: None,
    }
    .parse()
    .unwrap_err();
    assert!(matches!(error, SidecarError::BadRequest(_)), "{error:?}");

    let error = TaskIn {
        kind: "segmenter".to_string(),
        labels: None,
        floor_milli: None,
        window_samples: None,
        task: None,
        params: None,
    }
    .parse()
    .unwrap_err();
    assert!(matches!(error, SidecarError::Unsupported(_)), "{error:?}");
}

#[test]
fn the_wire_request_names_the_mode_and_its_fields() {
    let grid_spec = FrameSpec {
        source: PathBuf::from("/media/x.mp4"),
        mode: FrameMode::Grid {
            start: Seconds::from_integer(0),
            duration: Seconds::from_integer(1),
            fps: Seconds::from_integer(2),
        },
        width: 32,
        height: 24,
    };
    let grid = wire_request(SampleRequest::Frames(&grid_spec));
    let json = serde_json::to_value(&grid).unwrap();
    assert_eq!(json["mode"], "grid");
    assert_eq!(json["fps"], "2/1");
    assert_eq!(json["width"], 32);
    assert!(json.get("rate").is_none(), "{json}");

    let index_spec = FrameSpec {
        source: PathBuf::from("/media/x.mp4"),
        mode: FrameMode::Indices {
            rate: Seconds::new(30_000, 1001),
            indices: vec![0, 7],
        },
        width: 16,
        height: 12,
    };
    let index = wire_request(SampleRequest::Frames(&index_spec));
    let json = serde_json::to_value(&index).unwrap();
    assert_eq!(json["mode"], "indices");
    assert_eq!(json["rate"], "30000/1001");
    assert_eq!(json["indices"], serde_json::json!([0, 7]));
    assert!(json.get("start").is_none(), "{json}");

    let audio_spec = AudioSpec {
        source: PathBuf::from("/media/tone.wav"),
        start: Seconds::new(1, 2),
        duration: Seconds::from_integer(1),
        sample_rate: 48_000,
        channels: 1,
    };
    let audio = wire_request(SampleRequest::Audio(&audio_spec));
    let json = serde_json::to_value(&audio).unwrap();
    assert_eq!(json["mode"], "audio");
    assert_eq!(json["start"], "1/2");
    assert_eq!(json["duration"], "1/1");
    assert_eq!(json["sample_rate"], 48_000);
    assert_eq!(json["channels"], 1);
    assert!(json.get("width").is_none(), "{json}");
}

#[test]
fn an_external_task_names_the_advertised_capability_and_opaque_params() {
    let task = Task::External {
        name: "clip.frame_stats".to_string(),
        params: serde_json::json!({"min": 1, "labels": ["face"]}),
        window_samples: None,
    };
    assert_eq!(task.wire_name(), "clip.frame_stats");
    assert_eq!(
        serde_json::to_value(wire_task(&task)).unwrap(),
        serde_json::json!({
            "kind": "external",
            "task": "clip.frame_stats",
            "params": {"min": 1, "labels": ["face"]}
        })
    );

    let parsed = TaskIn {
        kind: "external".to_string(),
        labels: None,
        floor_milli: None,
        window_samples: None,
        task: Some("clip.frame_stats".to_string()),
        params: Some(serde_json::json!({"min": 1, "labels": ["face"]})),
    }
    .parse()
    .expect("external task");
    assert_eq!(parsed, task);

    // Absent params reach the child as one empty object, never as no value.
    let empty = TaskIn {
        kind: "external".to_string(),
        labels: None,
        floor_milli: None,
        window_samples: Some(4_800),
        task: Some("clip.audio_stats".to_string()),
        params: None,
    }
    .parse()
    .expect("external audio task");
    assert_eq!(
        empty,
        Task::External {
            name: "clip.audio_stats".to_string(),
            params: serde_json::json!({}),
            window_samples: Some(4_800),
        }
    );

    // A missing name, a zero window, and a typed task carrying the external
    // fields are all refused rather than guessed at.
    for task in [
        TaskIn {
            kind: "external".to_string(),
            labels: None,
            floor_milli: None,
            window_samples: None,
            task: None,
            params: None,
        },
        TaskIn {
            kind: "external".to_string(),
            labels: None,
            floor_milli: None,
            window_samples: Some(0),
            task: Some("clip.frame_stats".to_string()),
            params: None,
        },
        TaskIn {
            kind: "mean_luma".to_string(),
            labels: None,
            floor_milli: None,
            window_samples: None,
            task: Some("clip.frame_stats".to_string()),
            params: None,
        },
    ] {
        let error = task.parse().unwrap_err();
        assert!(matches!(error, SidecarError::BadRequest(_)), "{error:?}");
    }
}

#[test]
fn sidecar_responses_must_match_ids_and_carry_one_ok_or_error() {
    let mut bad = Cursor::new(b"not json\n".to_vec());
    assert!(matches!(
        read_response(&mut bad),
        Err(SidecarError::Protocol(_))
    ));

    let mut wrong_id = Cursor::new(br#"{"id":9,"ok":{"shutdown":true}}"#.to_vec());
    let response = read_response(&mut wrong_id).unwrap();
    let error = expect_ok::<super::wire::ShutdownOk>(response, 1).unwrap_err();
    assert!(error.to_string().contains("expected 1"), "{error}");

    let mut both = Cursor::new(br#"{"id":1,"ok":{},"error":{"code":"io","message":"x"}}"#.to_vec());
    let response = read_response(&mut both).unwrap();
    assert!(matches!(
        expect_ok::<super::wire::ShutdownOk>(response, 1),
        Err(SidecarError::Protocol(_))
    ));

    let mut neither = Cursor::new(br#"{"id":1}"#.to_vec());
    let response = read_response(&mut neither).unwrap();
    assert!(matches!(
        expect_ok::<super::wire::ShutdownOk>(response, 1),
        Err(SidecarError::Protocol(_))
    ));

    let mut unknown = Cursor::new(br#"{"id":1,"error":{"code":"wibble","message":"x"}}"#.to_vec());
    let response = read_response(&mut unknown).unwrap();
    assert!(matches!(
        expect_ok::<super::wire::ShutdownOk>(response, 1),
        Err(SidecarError::Protocol(_))
    ));

    let mut analyzer =
        Cursor::new(br#"{"id":1,"error":{"code":"bad_request","message":"bad field"}}"#.to_vec());
    let response = read_response(&mut analyzer).unwrap();
    match expect_ok::<super::wire::ShutdownOk>(response, 1) {
        Err(SidecarError::Analyzer { code, message }) => {
            assert_eq!(code, ErrorCode::BadRequest);
            assert_eq!(message, "bad field");
        }
        other => panic!("expected a typed analyzer error, got {other:?}"),
    }
}

#[test]
fn a_request_kind_must_agree_with_its_mode() {
    let request = |kind: &str, mode: &str| AnalyzeRequest {
        _id: 1,
        _method: "analyze".to_string(),
        input: InputRefOwned {
            kind: kind.to_string(),
            sample: "0123456789abcdef".to_string(),
            data: "/abs/data.raw".to_string(),
            meta: "/abs/meta.json".to_string(),
        },
        request: RequestIn {
            mode: mode.to_string(),
            start: Some("0/1".to_string()),
            duration: Some("1/1".to_string()),
            fps: Some("1/1".to_string()),
            rate: None,
            indices: None,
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
        stage: "/abs/stage".to_string(),
        limits: LimitsIn {
            max_product_bytes: DEFAULT_MAX_PRODUCT_BYTES,
        },
    };
    for (kind, mode) in [("frames", "audio"), ("audio", "grid"), ("wav", "grid")] {
        let error = analyze_request(&request(kind, mode)).unwrap_err();
        assert!(
            matches!(
                error,
                SidecarError::BadRequest(_) | SidecarError::Unsupported(_)
            ),
            "{kind}/{mode}: {error:?}"
        );
    }
}
