use super::*;
use crate::frames::{Face, Frame};

fn mar_frame(t: f64, left: f64, right: f64) -> Frame {
    Frame {
        t: Some(t),
        faces: vec![
            Face {
                x: Some(0.3),
                mar: Some(left),
                ..Face::default()
            },
            Face {
                x: Some(0.7),
                mar: Some(right),
                ..Face::default()
            },
        ],
        ..Frame::default()
    }
}

fn frames(rows: Vec<Frame>) -> FrameSet {
    let mut set = FrameSet::new();
    set.insert(1, rows);
    set
}

fn turn(start: f64, end: f64, speaker: &str) -> Turn {
    Turn {
        start,
        end,
        speaker: speaker.into(),
    }
}

#[test]
fn a_talking_left_mouth_maps_the_speaker_left() {
    let rows = (0..8)
        .map(|i| mar_frame(i as f64, if i % 2 == 0 { 0.05 } else { 0.30 }, 0.05))
        .collect();
    let map = speaker_side_map(
        &[turn(0.0, 8.0, "speaker_0")],
        &frames(rows),
        &BTreeMap::new(),
    );
    assert_eq!(map.side_map["speaker_0"], Side::Left);
    assert!(map.confidence >= CONFIDENCE_FLOOR, "{}", map.confidence);
}

#[test]
fn a_higher_baseline_does_not_flip_the_result() {
    // The right face rests much higher but barely moves; the left mouth
    // oscillates during the turn, so activity (not raw MAR) decides.
    let rows = (0..40)
        .map(|i| {
            let t = i as f64 * 0.25;
            let talking = (4.0..=12.0).contains(&t);
            mar_frame(
                t,
                if talking {
                    0.05 + (i % 2) as f64 * 0.15
                } else {
                    0.03
                },
                0.20 + (i % 2) as f64 * 0.005,
            )
        })
        .collect();
    let map = speaker_side_map(
        &[turn(4.0, 12.0, "speaker_0")],
        &frames(rows),
        &BTreeMap::new(),
    );
    assert_eq!(map.side_map["speaker_0"], Side::Left);
}

#[test]
fn unobserved_turns_do_not_dilute_confidence() {
    let rows = (0..40)
        .map(|i| {
            let t = i as f64 * 0.25;
            let talking = (4.0..=6.0).contains(&t);
            mar_frame(t, if talking { 0.28 } else { 0.03 }, 0.05)
        })
        .collect();
    let mut turns: Vec<Turn> = (0..30)
        .map(|i| {
            turn(
                1000.0 + i as f64 * 5.0,
                1003.0 + i as f64 * 5.0,
                "speaker_0",
            )
        })
        .collect();
    turns.push(turn(4.0, 6.0, "speaker_0"));
    let map = speaker_side_map(&turns, &frames(rows), &BTreeMap::new());
    assert_eq!(map.side_map["speaker_0"], Side::Left);
    assert!(map.confidence >= CONFIDENCE_FLOOR, "{}", map.confidence);
}

#[test]
fn no_mouth_motion_is_off_screen_not_a_seat() {
    let rows = (0..80)
        .map(|i| {
            let t = i as f64 * 0.25;
            let talking = t <= 8.0;
            mar_frame(t, if talking && i % 2 == 0 { 0.30 } else { 0.05 }, 0.05)
        })
        .collect();
    let map = speaker_side_map(
        &[turn(0.0, 8.0, "speaker_0"), turn(10.0, 18.0, "speaker_1")],
        &frames(rows),
        &BTreeMap::new(),
    );
    assert_eq!(map.side_map["speaker_0"], Side::Left);
    assert_eq!(map.side_map["speaker_1"], Side::Off);
}

#[test]
fn an_off_screen_dominant_does_not_consume_a_seat() {
    let rows = (0..120)
        .map(|i| {
            let t = i as f64 * 0.25;
            let left = (14.0..=20.0).contains(&t);
            let right = (22.0..=28.0).contains(&t);
            mar_frame(
                t,
                if left && i % 2 == 0 { 0.30 } else { 0.05 },
                if right && i % 2 == 0 { 0.30 } else { 0.05 },
            )
        })
        .collect();
    let map = speaker_side_map(
        &[
            turn(0.0, 12.0, "speaker_0"),
            turn(14.0, 20.0, "speaker_1"),
            turn(22.0, 28.0, "speaker_2"),
        ],
        &frames(rows),
        &BTreeMap::new(),
    );
    assert_eq!(map.side_map["speaker_0"], Side::Off);
    let seats: BTreeMap<Side, ()> = [map.side_map["speaker_1"], map.side_map["speaker_2"]]
        .into_iter()
        .map(|side| (side, ()))
        .collect();
    assert!(seats.contains_key(&Side::Left) && seats.contains_key(&Side::Right));
    assert!(
        map.basis.starts_with("speaker_1->"),
        "assignment order follows speaking order: {}",
        map.basis
    );
}

#[test]
fn a_full_manual_map_is_trusted_and_a_partial_pin_keeps_auto_confidence() {
    let rows: Vec<Frame> = (0..40)
        .map(|i| {
            mar_frame(
                i as f64 * 0.25,
                if i % 2 == 0 { 0.05 } else { 0.3 },
                if i % 2 == 0 { 0.05 } else { 0.3 },
            )
        })
        .collect();
    let turns = [turn(0.0, 5.0, "speaker_0"), turn(5.0, 10.0, "speaker_1")];
    let auto = speaker_side_map(&turns, &frames(rows.clone()), &BTreeMap::new());
    assert!(auto.confidence < CONFIDENCE_FLOOR, "{}", auto.confidence);

    let mut partial_pins = BTreeMap::new();
    partial_pins.insert("speaker_0".to_string(), Side::Left);
    let partial = speaker_side_map(&turns, &frames(rows), &partial_pins);
    assert_eq!(partial.side_map["speaker_0"], Side::Left);
    assert_eq!(partial.confidence, auto.confidence);

    let mut full_pins = BTreeMap::new();
    full_pins.insert("speaker_0".to_string(), Side::Left);
    full_pins.insert("speaker_1".to_string(), Side::Right);
    let full = speaker_side_map(&turns, &frames(vec![]), &full_pins);
    assert_eq!(full.confidence, 1.0);
    assert_eq!(full.basis, "manual mapping");
    assert_eq!(full.side_map["speaker_1"], Side::Right);
}

#[test]
fn mouth_motion_wins_even_when_mar_points_to_the_wrong_side() {
    let rows: Vec<Frame> = (0..60)
        .map(|i| {
            let t = i as f64 * 0.25;
            let talking = (4.0..=10.0).contains(&t);
            Frame {
                t: Some(t),
                faces: vec![
                    Face {
                        x: Some(0.3),
                        mar: Some(if talking { 0.02 } else { 0.10 }),
                        mouth_motion: Some(if talking { 12.0 } else { 0.5 }),
                        ..Face::default()
                    },
                    Face {
                        x: Some(0.7),
                        mar: Some(if talking { 0.30 } else { 0.02 }),
                        mouth_motion: Some(if talking { 0.4 } else { 0.5 }),
                        ..Face::default()
                    },
                ],
                ..Frame::default()
            }
        })
        .collect();
    let map = speaker_side_map(
        &[turn(4.0, 10.0, "speaker_0")],
        &frames(rows),
        &BTreeMap::new(),
    );
    assert_eq!(map.side_map["speaker_0"], Side::Left);
    assert!(
        map.confidence >= CONFIDENCE_FLOOR,
        "motion contrast carries confidence: {}",
        map.confidence
    );
}

#[test]
fn mouth_motion_maps_the_right_seat() {
    let rows: Vec<Frame> = (0..60)
        .map(|i| {
            let t = i as f64 * 0.25;
            let talking = (4.0..=10.0).contains(&t);
            Frame {
                t: Some(t),
                faces: vec![
                    Face {
                        x: Some(0.3),
                        mar: Some(if talking { 0.25 } else { 0.02 }),
                        mouth_motion: Some(if talking { 0.3 } else { 0.4 }),
                        ..Face::default()
                    },
                    Face {
                        x: Some(0.7),
                        mar: Some(if talking { 0.02 } else { 0.10 }),
                        mouth_motion: Some(if talking { 14.0 } else { 0.4 }),
                        ..Face::default()
                    },
                ],
                ..Frame::default()
            }
        })
        .collect();
    let map = speaker_side_map(
        &[turn(4.0, 10.0, "speaker_0")],
        &frames(rows),
        &BTreeMap::new(),
    );
    assert_eq!(map.side_map["speaker_0"], Side::Right);
}

#[test]
fn no_sampled_frames_is_unknown() {
    let map = speaker_side_map(
        &[turn(30.0, 40.0, "speaker_2")],
        &frames(vec![]),
        &BTreeMap::new(),
    );
    assert_eq!(map.side_map["speaker_2"], Side::Unknown);
    assert_eq!(map.confidence, 0.0);
}

#[test]
fn dominant_side_uses_overlap_and_the_confidence_floor() {
    let mut pins = BTreeMap::new();
    pins.insert("speaker_0".to_string(), Side::Left);
    pins.insert("speaker_1".to_string(), Side::Right);
    let map = speaker_side_map(&[turn(0.0, 10.0, "speaker_0")], &frames(vec![]), &pins);
    assert_eq!(
        dominant_side(&[turn(0.0, 10.0, "speaker_0")], &map, 2.0, 4.0),
        Some(Side::Left)
    );
    let low = SpeakerMap {
        side_map: map.side_map.clone(),
        confidence: 0.4,
        basis: String::new(),
        manual: BTreeMap::new(),
    };
    assert_eq!(
        dominant_side(&[turn(0.0, 10.0, "speaker_0")], &low, 2.0, 4.0),
        None
    );
}

#[test]
fn dominant_side_sums_speaking_time_per_speaker() {
    let mut pins = BTreeMap::new();
    pins.insert("speaker_0".to_string(), Side::Left);
    pins.insert("speaker_1".to_string(), Side::Right);
    let map = speaker_side_map(&[turn(0.0, 7.0, "speaker_0")], &frames(vec![]), &pins);
    // Two short speaker_0 turns total 4 s; one speaker_1 turn is 3 s.
    assert_eq!(
        dominant_side(
            &[
                turn(0.0, 2.0, "speaker_0"),
                turn(2.0, 4.0, "speaker_0"),
                turn(4.0, 7.0, "speaker_1"),
            ],
            &map,
            0.0,
            7.0
        ),
        Some(Side::Left)
    );
}

#[test]
fn pins_parse_and_reject_bad_values() {
    let pins = parse_pins(&[
        "speaker_0=left".into(),
        "speaker_1 = RIGHT ".into(),
        "speaker_2=auto".into(),
    ])
    .expect("pins");
    assert_eq!(pins["speaker_0"], Side::Left);
    assert_eq!(pins["speaker_1"], Side::Right);
    assert!(!pins.contains_key("speaker_2"));
    assert!(parse_pins(&["speaker_0".into()]).is_err());
    assert!(parse_pins(&["=left".into()]).is_err());
    assert!(parse_pins(&["speaker_0=sideways".into()]).is_err());
}

#[test]
fn read_turns_accepts_an_array_or_jsonl() {
    let dir = tempfile::tempdir().expect("temp dir");
    let array = dir.path().join("array.json");
    std::fs::write(&array, r#"[{"start":0,"end":1,"speaker":"speaker_0"}]"#).expect("array");
    assert_eq!(
        read_turns(&array).expect("array turns"),
        vec![turn(0.0, 1.0, "speaker_0")]
    );
    let jsonl = dir.path().join("turns.jsonl");
    std::fs::write(
        &jsonl,
        "{\"start\":0,\"end\":1,\"speaker\":\"speaker_0\"}\n\n{\"start\":1,\"end\":2,\"speaker\":\"speaker_1\"}\n",
    )
    .expect("jsonl");
    assert_eq!(read_turns(&jsonl).expect("jsonl turns").len(), 2);
}
#[test]
fn clear_mar_beats_noisy_mouth_motion() {
    let rows: Vec<Frame> = (0..40)
        .map(|i| {
            let t = i as f64 * 0.25;
            let talking = (4.0..=10.0).contains(&t);
            Frame {
                t: Some(t),
                faces: vec![
                    Face {
                        x: Some(0.3),
                        mar: Some(if talking { 0.30 } else { 0.03 }),
                        mouth_motion: Some(10.1),
                        ..Face::default()
                    },
                    Face {
                        x: Some(0.7),
                        mar: Some(0.03),
                        mouth_motion: Some(10.0),
                        ..Face::default()
                    },
                ],
                ..Frame::default()
            }
        })
        .collect();
    let map = speaker_side_map(
        &[turn(4.0, 10.0, "speaker_0")],
        &frames(rows),
        &BTreeMap::new(),
    );
    assert_eq!(map.side_map["speaker_0"], Side::Left, "{}", map.basis);
    assert!(map.confidence >= CONFIDENCE_FLOOR, "{}", map.basis);
}

#[test]
fn a_second_speaker_with_the_same_evidence_is_not_forced_opposite() {
    let rows: Vec<Frame> = (0..40)
        .map(|i| {
            let t = i as f64 * 0.25;
            let talking = (2.0..=8.0).contains(&t);
            Frame {
                t: Some(t),
                faces: vec![
                    Face {
                        x: Some(0.3),
                        mar: Some(if talking && i % 2 == 0 { 0.30 } else { 0.03 }),
                        ..Face::default()
                    },
                    Face {
                        x: Some(0.7),
                        mar: Some(0.03),
                        ..Face::default()
                    },
                ],
                ..Frame::default()
            }
        })
        .collect();
    let map = speaker_side_map(
        &[turn(2.0, 5.0, "speaker_0"), turn(5.0, 8.0, "speaker_1")],
        &frames(rows),
        &BTreeMap::new(),
    );
    assert_eq!(map.side_map["speaker_0"], Side::Left, "{}", map.basis);
    assert_eq!(
        map.side_map["speaker_1"],
        Side::Unknown,
        "same-side evidence must not force the other speaker opposite: {}",
        map.basis
    );
}

#[test]
fn noisy_tied_mouth_motion_does_not_report_high_confidence() {
    let rows: Vec<Frame> = (0..64)
        .map(|i| {
            let t = i as f64 * 0.5;
            let talking = (4.0..=28.0).contains(&t);
            let left = if talking && i % 2 == 0 { 18.0 } else { 10.0 };
            let right = if talking && i % 2 == 1 { 18.0 } else { 10.0 };
            Frame {
                t: Some(t),
                faces: vec![
                    Face {
                        x: Some(0.3),
                        mar: Some(if i % 3 == 0 { 0.08 } else { 0.04 }),
                        mouth_motion: Some(left),
                        ..Face::default()
                    },
                    Face {
                        x: Some(0.7),
                        mar: Some(if i % 3 == 1 { 0.08 } else { 0.04 }),
                        mouth_motion: Some(right),
                        ..Face::default()
                    },
                ],
                ..Frame::default()
            }
        })
        .collect();
    let map = speaker_side_map(
        &[turn(4.0, 28.0, "speaker_0")],
        &frames(rows),
        &BTreeMap::new(),
    );
    assert!(
        map.confidence < CONFIDENCE_FLOOR,
        "a balanced noisy signal must not report high confidence: {} (conf {})",
        map.basis,
        map.confidence
    );
    assert_eq!(
        dominant_side(&[turn(4.0, 28.0, "speaker_0")], &map, 4.0, 28.0),
        None,
        "a low-confidence map must not steer a seat"
    );
}
