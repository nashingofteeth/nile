use super::*;

fn live(cam: f64) -> FrameSample {
    FrameSample {
        cam: Some(cam),
        luma: Some(70.0),
        faces: Vec::new(),
        activity: Some(Activity {
            mag: Some(1_200_000.0),
        }),
        faces_available: None,
        mouth_available: None,
    }
}

fn frozen(cam: f64) -> FrameSample {
    FrameSample {
        cam: Some(cam),
        luma: Some(70.0),
        faces: Vec::new(),
        activity: Some(Activity { mag: Some(10.0) }),
        faces_available: None,
        mouth_available: None,
    }
}

fn black(cam: f64) -> FrameSample {
    FrameSample {
        cam: Some(cam),
        luma: Some(0.0),
        faces: Vec::new(),
        activity: Some(Activity { mag: Some(0.0) }),
        faces_available: None,
        mouth_available: None,
    }
}

fn face() -> FrameSample {
    FrameSample {
        cam: Some(1.0),
        luma: Some(70.0),
        faces: vec![FaceBox {
            x: Some(0.5),
            ..FaceBox::default()
        }],
        activity: Some(Activity {
            mag: Some(1_000_000.0),
        }),
        faces_available: None,
        mouth_available: None,
    }
}

#[test]
fn moving_work_cams_are_live() {
    let score = score_evidence(
        &[live(2.0), live(2.0), live(3.0), face()],
        ScoreOptions::default(),
    );
    assert_eq!(score.verdict, VisualVerdict::Live);
    assert_eq!(score.motion_share, 1.0);
    assert_eq!(score.face_share, Some(1.0));
}

#[test]
fn a_frozen_work_cam_is_static_not_live() {
    let score = score_evidence(
        &[frozen(2.0), frozen(2.0), frozen(3.0), frozen(3.0)],
        ScoreOptions::default(),
    );
    assert_eq!(score.verdict, VisualVerdict::Static);
}

#[test]
fn black_work_cams_are_unusable() {
    assert_eq!(
        score_evidence(
            &[black(1.0), black(2.0), black(3.0)],
            ScoreOptions::default()
        )
        .verdict,
        VisualVerdict::Unusable
    );
    assert_eq!(
        score_evidence(&[face(), black(2.0), black(3.0)], ScoreOptions::default()).verdict,
        VisualVerdict::Unusable
    );
}

#[test]
fn a_group_subject_box_is_not_evidence() {
    let frame = || FrameSample {
        cam: Some(2.0),
        luma: Some(70.0),
        faces: Vec::new(),
        activity: Some(Activity { mag: Some(0.0) }),
        faces_available: None,
        mouth_available: None,
    };
    let score = score_evidence(&[frame(), frame(), frame()], ScoreOptions::default());
    assert_eq!(score.verdict, VisualVerdict::Static);
}

#[test]
fn the_first_frame_without_flow_is_not_frozen() {
    let no_flow = FrameSample {
        cam: Some(2.0),
        luma: Some(70.0),
        faces: Vec::new(),
        activity: None,
        faces_available: None,
        mouth_available: None,
    };
    let score = score_evidence(
        &[no_flow, live(2.0), live(2.0), live(2.0)],
        ScoreOptions::default(),
    );
    assert_eq!(score.motion_share, 1.0);
}

#[test]
fn frame_rows_parse_leniently() {
    let live = FrameSample::from_json(&serde_json::json!({
        "cam": 2, "luma": 70, "faces": null, "activity": {"mag": "1000000"}
    }))
    .expect("row");
    assert_eq!(live.cam, Some(2.0));
    assert!(live.faces.is_empty());
    assert_eq!(live.activity.expect("activity").mag, Some(1_000_000.0));
    assert!(
        FrameSample::from_json(&serde_json::json!({"cam": "2", "luma": 70}))
            .expect("row")
            .cam
            .is_none()
    );
    assert!(FrameSample::from_json(&serde_json::json!(null)).is_none());
    let scalar = FrameSample::from_json(&serde_json::json!({
        "cam": 2, "luma": 70, "activity": 5
    }))
    .expect("row");
    assert!(
        scalar.activity.is_some(),
        "a non-null scalar still counts as flow"
    );
    let frozen = score_evidence(
        &[scalar.clone(), scalar.clone(), scalar],
        ScoreOptions::default(),
    );
    assert_eq!(frozen.verdict, VisualVerdict::Static);
}

#[test]
fn no_frames_is_unknown_never_a_pass() {
    let score = score_evidence(&[], ScoreOptions::default());
    assert_eq!(score.verdict, VisualVerdict::Unknown);
    assert_eq!(score.notes, ["no frames sampled"]);
}

#[test]
fn shown_steps_come_first_then_hits() {
    let item = WindowItem {
        steps: vec![
            WindowStep {
                step: "freezer".into(),
                status: "shown".into(),
                shoot: Some("a".into()),
                start: Some(3800.0),
                end: Some(3900.0),
            },
            WindowStep {
                step: "clips".into(),
                status: "absent".into(),
                shoot: None,
                start: None,
                end: None,
            },
        ],
        hits: vec![WindowHit {
            shoot: "a".into(),
            start: Some(100.0),
            end: Some(110.0),
            kind: Some("mention".into()),
            confidence: Some(0.9),
        }],
    };
    let candidates = window_candidates(&item);
    assert_eq!(candidates[0].kind.as_deref(), Some("step"));
    assert_eq!(candidates.len(), 2);
}

fn candidate(shoot: &str, start: f64, end: f64, kind: &str, confidence: f64) -> WindowCandidate {
    WindowCandidate {
        shoot: shoot.into(),
        start,
        end,
        kind: Some(kind.into()),
        step: None,
        confidence,
    }
}

#[test]
fn a_demonstrated_step_outranks_a_high_confidence_mention() {
    let windows = choose_windows(
        &[
            candidate("a", 100.0, 110.0, "mention", 0.95),
            candidate("b", 5000.0, 5100.0, "step", 1.0),
            candidate("a", 3000.0, 3050.0, "demo", 0.8),
        ],
        &BTreeMap::from([("a".into(), 9000.0), ("b".into(), 9000.0)]),
        10.0,
        2,
    );
    assert_eq!(
        windows
            .iter()
            .map(|window| (window.shoot.as_str(), window.start))
            .collect::<Vec<_>>(),
        [("a", 2990.0), ("b", 4990.0)]
    );
}

#[test]
fn nearby_moments_of_one_take_are_not_sampled_twice() {
    let windows = choose_windows(
        &[
            candidate("a", 100.0, 110.0, "demo", 0.9),
            candidate("a", 120.0, 130.0, "demo", 0.8),
            candidate("a", 900.0, 910.0, "teach", 0.7),
        ],
        &BTreeMap::from([("a".into(), 1000.0)]),
        10.0,
        2,
    );
    assert_eq!(windows.len(), 2);
    assert_eq!(
        windows
            .iter()
            .map(|window| window.start)
            .collect::<Vec<_>>(),
        [90.0, 890.0]
    );
}

#[test]
fn a_kindless_hit_does_not_outrank_a_teach() {
    let item = WindowItem {
        steps: Vec::new(),
        hits: vec![
            WindowHit {
                shoot: "a".into(),
                start: Some(100.0),
                end: Some(110.0),
                kind: None,
                confidence: Some(0.9),
            },
            WindowHit {
                shoot: "b".into(),
                start: Some(200.0),
                end: Some(210.0),
                kind: Some("teach".into()),
                confidence: Some(0.1),
            },
        ],
    };
    let windows = choose_windows(&window_candidates(&item), &BTreeMap::new(), 10.0, 1);
    assert_eq!(windows[0].shoot, "b");
}

#[test]
fn mixed_case_shoots_sort_like_clipgen() {
    let windows = choose_windows(
        &[
            candidate("B", 200.0, 210.0, "teach", 0.5),
            candidate("a", 100.0, 110.0, "teach", 0.5),
        ],
        &BTreeMap::new(),
        0.0,
        2,
    );
    assert_eq!(window_signature(&windows), "a@100-110|B@200-210");
    let windows = choose_windows(
        &[
            candidate("s2", 200.0, 210.0, "demo", 0.5),
            candidate("S1", 100.0, 110.0, "demo", 0.5),
        ],
        &BTreeMap::new(),
        0.0,
        2,
    );
    assert_eq!(window_signature(&windows), "S1@100-110|s2@200-210");
}

#[test]
fn a_shown_step_without_an_end_uses_ten_seconds() {
    let item = WindowItem {
        steps: vec![WindowStep {
            step: "cut".into(),
            status: "shown".into(),
            shoot: Some("a".into()),
            start: Some(100.0),
            end: None,
        }],
        hits: Vec::new(),
    };
    let windows = choose_windows(&window_candidates(&item), &BTreeMap::new(), 0.0, 1);
    assert_eq!(windows[0].end, 110.0);
}

#[test]
fn static_needs_three_flow_frames() {
    assert_eq!(
        score_evidence(&[frozen(2.0), frozen(2.0)], ScoreOptions::default()).verdict,
        VisualVerdict::Live
    );
    assert_eq!(
        score_evidence(
            &[frozen(2.0), frozen(2.0), frozen(2.0)],
            ScoreOptions::default()
        )
        .verdict,
        VisualVerdict::Static
    );
}

#[test]
fn black_share_is_over_all_cameras() {
    let score = score_evidence(&[face(), live(2.0)], ScoreOptions::default());
    assert_eq!(score.black_share, 0.0);
    let mixed = score_evidence(
        &[
            FrameSample {
                cam: Some(1.0),
                luma: Some(0.0),
                ..FrameSample::default()
            },
            live(2.0),
        ],
        ScoreOptions::default(),
    );
    assert_eq!(mixed.black_share, 0.5);
}

#[test]
fn windows_with_a_half_second_gap_merge() {
    let windows = choose_windows(
        &[
            candidate("a", 100.0, 159.5, "demo", 0.9),
            candidate("a", 160.0, 170.0, "demo", 0.8),
        ],
        &BTreeMap::new(),
        0.0,
        2,
    );
    assert_eq!(windows.len(), 1, "{windows:?}");
    assert_eq!(windows[0].start, 100.0);
    assert_eq!(windows[0].end, 170.0);
    assert_eq!(windows[0].hits.len(), 2);
}

#[test]
fn windows_over_a_half_second_apart_stay_separate() {
    let windows = choose_windows(
        &[
            candidate("a", 100.0, 159.4, "demo", 0.9),
            candidate("a", 160.0, 170.0, "demo", 0.8),
        ],
        &BTreeMap::new(),
        0.0,
        2,
    );
    assert_eq!(windows.len(), 2, "{windows:?}");
}

#[test]
fn identical_windows_match_and_moved_windows_do_not() {
    let a = [Window {
        shoot: "s".into(),
        start: 100.2,
        end: 200.4,
        hits: Vec::new(),
    }];
    assert_eq!(
        window_signature(&a),
        window_signature(&[Window {
            shoot: "s".into(),
            start: 100.4,
            end: 199.6,
            hits: Vec::new(),
        }])
    );
    assert_ne!(
        window_signature(&a),
        window_signature(&[Window {
            shoot: "s".into(),
            start: 300.0,
            end: 400.0,
            hits: Vec::new(),
        }])
    );
}

#[test]
fn fractional_face_cam_keeps_its_label() {
    let frame = FrameSample {
        cam: Some(1.5),
        luma: Some(70.0),
        faces: vec![FaceBox {
            x: Some(0.5),
            ..FaceBox::default()
        }],
        activity: Some(Activity {
            mag: Some(1_000_000.0),
        }),
        faces_available: None,
        mouth_available: None,
    };
    let score = score_evidence(
        &[frame],
        ScoreOptions {
            face_cam: 1.5,
            ..ScoreOptions::default()
        },
    );
    assert!(
        score.notes.iter().any(|note| note.contains("CAM1.5")),
        "{score:?}"
    );
}

#[test]
fn missing_face_detection_is_named_not_counted_as_zero_faces() {
    let frames = vec![
        FrameSample {
            cam: Some(1.0),
            luma: Some(70.0),
            faces: Vec::new(),
            activity: Some(Activity {
                mag: Some(1_000_000.0),
            }),
            faces_available: Some(false),
            mouth_available: None,
        },
        FrameSample {
            cam: Some(2.0),
            luma: Some(70.0),
            faces: Vec::new(),
            activity: Some(Activity {
                mag: Some(1_000_000.0),
            }),
            faces_available: Some(false),
            mouth_available: None,
        },
    ];
    let score = score_evidence(&frames, ScoreOptions::default());
    assert!(!score.faces_available);
    assert!(score.face_share.is_none(), "{score:?}");
    assert!(
        score
            .notes
            .iter()
            .any(|note| note.contains("face detection unavailable")),
        "{score:?}"
    );
    assert!(
        !score.notes.iter().any(|note| note.contains("face on CAM1")),
        "{score:?}"
    );
}

#[test]
fn unavailable_faces_are_noted_even_without_a_face_cam() {
    let frames = vec![FrameSample {
        cam: Some(2.0),
        luma: Some(70.0),
        faces: Vec::new(),
        activity: Some(Activity {
            mag: Some(1_000_000.0),
        }),
        faces_available: Some(false),
        mouth_available: None,
    }];
    let score = score_evidence(&frames, ScoreOptions::default());
    assert!(!score.faces_available);
    assert!(score.face_share.is_none(), "{score:?}");
    assert!(
        score
            .notes
            .iter()
            .any(|note| note.contains("face detection unavailable")),
        "{score:?}"
    );
}

#[test]
fn available_face_detection_still_reports_the_face() {
    let frames = vec![
        FrameSample {
            cam: Some(1.0),
            luma: Some(70.0),
            faces: vec![FaceBox {
                x: Some(0.5),
                ..FaceBox::default()
            }],
            activity: Some(Activity {
                mag: Some(1_000_000.0),
            }),
            faces_available: Some(true),
            mouth_available: None,
        },
        FrameSample {
            cam: Some(2.0),
            luma: Some(70.0),
            faces: Vec::new(),
            activity: Some(Activity {
                mag: Some(1_000_000.0),
            }),
            faces_available: Some(true),
            mouth_available: None,
        },
    ];
    let score = score_evidence(&frames, ScoreOptions::default());
    assert!(score.faces_available);
    assert_eq!(score.face_share, Some(1.0));
    assert!(
        score
            .notes
            .iter()
            .any(|note| note.contains("face on CAM1 in 1/1")),
        "{score:?}"
    );
}

#[test]
fn mar_yaw_and_mouth_availability_survive_json() {
    let frame = FrameSample::from_json(&serde_json::json!({
        "cam": 1,
        "faces": [{"x": 0.5, "yaw": 0.05, "mar": 0.12}],
        "mouthAvailable": true
    }))
    .expect("frame");
    assert_eq!(frame.faces[0].yaw, Some(0.05));
    assert_eq!(frame.faces[0].mar, Some(0.12));
    assert_eq!(frame.mouth_available, Some(true));
}
