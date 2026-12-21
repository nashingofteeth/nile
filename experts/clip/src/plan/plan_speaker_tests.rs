//! Speaker-aware crop wiring: a confident side resolves to the candidate camera's seat.

use super::*;
use crate::candidate::CandidateSource;
use crate::crop_plan::CropHint;
use crate::plan::angle_post::reangle_face_without_seat;
use crate::speakers::Side;
use crate::subjects::{Seats, Subjects};
use nle_core::{Asset, MediaGroup, MediaPart, Project};

fn asset(id: u32, name: &str) -> Asset {
    Asset {
        id,
        path: name.into(),
        probe: nle_core::testing::Probe::new().duration("60").build(),
    }
}

fn project() -> Project {
    let mut project = Project::new();
    project.media.push(asset(1, "cam1.mp4"));
    project.media.push(asset(2, "cam2.mp4"));
    for cam in [1, 2] {
        project.groups.push(MediaGroup::new(
            cam,
            format!("CAM {cam}"),
            vec![MediaPart {
                asset: cam,
                group_start: Seconds::from_integer(0),
                file_start: Seconds::from_integer(0),
                duration: Seconds::from_integer(60),
            }],
        ));
    }
    project
}

fn candidate(asset: u32, name: &str) -> Candidate {
    Candidate {
        source: CandidateSource::Deterministic,
        asset,
        asset_name: name.into(),
        start: Seconds::from_integer(10),
        end: Seconds::from_integer(20),
        moments: Vec::new(),
        words: Vec::new(),
        score: 1,
        rationale: String::new(),
    }
}

fn write_inputs(dir: &std::path::Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let frames = dir.join("frames.json");
    let mut rows = Vec::new();
    for i in 0..5 {
        rows.push(format!(
            r#"{{"cam":1,"t":{i},"faces":[{{"x":0.35,"mar":0.05}},{{"x":0.7,"mar":0.05}}]}}"#
        ));
        rows.push(format!(
            r#"{{"cam":2,"t":{i},"faces":[{{"x":0.2,"mar":0.05}},{{"x":0.55,"mar":0.05}}]}}"#
        ));
    }
    std::fs::write(&frames, format!(r#"{{"frames":[{}]}}"#, rows.join(","))).expect("frames");
    let turns = dir.join("turns.jsonl");
    std::fs::write(&turns, r#"{"start":10,"end":20,"speaker":"speaker_0"}"#).expect("turns");
    (frames, turns)
}

#[test]
fn a_show_speaker_map_steers_the_side() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (frames, turns) = write_inputs(dir.path());
    let path = dir.path().join("speakers.json");
    let map = crate::speakers::SpeakerMap {
        side_map: std::collections::BTreeMap::from([(
            "speaker_0".to_string(),
            crate::speakers::Side::Right,
        )]),
        confidence: 1.0,
        basis: "show-level".into(),
        manual: std::collections::BTreeMap::new(),
    };
    std::fs::write(&path, serde_json::to_vec(&map).expect("json")).expect("speakers");
    let options = SelectOptions {
        frames: Some(frames),
        turns: Some(turns),
        speakers: Some(path),
        ..SelectOptions::default()
    };
    let hint = planned_speaker_crop(&project(), &candidate(2, "cam2.mp4"), &options).expect("crop");
    assert_eq!(hint.side, Some(Side::Right));
}

#[test]
fn a_pin_crop_side_overrides_the_turn_timeline() {
    let mut hint = CropHint {
        side: Some(Side::Left),
        seat: None,
        segments: vec![(
            Seconds::from_integer(10),
            Seconds::from_integer(20),
            Side::Left,
        )],
        timeline: Vec::new(),
    };
    let corrections = crate::pins::Corrections {
        pins: vec![crate::pins::Pin {
            start: 12.0,
            end: 15.0,
            cam: 1,
            crop_side: Some(Side::Right),
            sequence: Some(1),
            sources: Vec::new(),
        }],
        ..crate::pins::Corrections::default()
    };
    apply_pin_crop_sides(
        &project(),
        &mut hint,
        &candidate(1, "cam1.mp4"),
        &corrections,
        Some(1),
    );
    assert_eq!(
        hint.segments,
        vec![
            (
                Seconds::from_integer(10),
                Seconds::from_integer(12),
                Side::Left
            ),
            (
                Seconds::from_integer(12),
                Seconds::from_integer(15),
                Side::Right
            ),
            (
                Seconds::from_integer(15),
                Seconds::from_integer(20),
                Side::Left
            ),
        ]
    );
}

#[test]
fn a_confident_side_maps_to_the_candidate_camera_seat() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (frames, turns) = write_inputs(dir.path());
    let options = SelectOptions {
        frames: Some(frames),
        turns: Some(turns),
        speaker_pins: crate::speakers::parse_pins(&["speaker_0=right".into()]).expect("pins"),
        ..SelectOptions::default()
    };
    // CAM 2's right seat is 0.55, distinct from the face cam's 0.7.
    let hint = planned_speaker_crop(&project(), &candidate(2, "cam2.mp4"), &options).expect("crop");
    assert_eq!(hint.side, Some(Side::Right));
    assert_eq!(hint.seat, Some(0.55));
}

#[test]
fn a_show_subjects_map_wins_over_the_clip_frames() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (frames, turns) = write_inputs(dir.path());
    let mut seats = std::collections::BTreeMap::new();
    seats.insert(
        2,
        Seats::Pair {
            left: 0.1,
            right: 0.9,
        },
    );
    let show = Subjects {
        version: 1,
        seats,
        work: std::collections::BTreeMap::new(),
        samples: 1,
    };
    let path = dir.path().join("subjects.json");
    std::fs::write(&path, serde_json::to_vec(&show).expect("json")).expect("subjects");
    let options = SelectOptions {
        frames: Some(frames),
        turns: Some(turns),
        speaker_pins: crate::speakers::parse_pins(&["speaker_0=right".into()]).expect("pins"),
        subjects: Some(path),
        ..SelectOptions::default()
    };
    let hint = planned_speaker_crop(&project(), &candidate(2, "cam2.mp4"), &options).expect("crop");
    assert_eq!(
        hint.seat,
        Some(0.9),
        "the show map's seat, not the clip frames'"
    );
}

#[test]
fn a_two_person_exchange_holds_then_ramps_before_the_next_turn() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (frames, _) = write_inputs(dir.path());
    let turns = dir.path().join("turns-two.jsonl");
    std::fs::write(
        &turns,
        "{\"start\":10,\"end\":15,\"speaker\":\"speaker_a\"}\n\
         {\"start\":15,\"end\":20,\"speaker\":\"speaker_b\"}\n",
    )
    .expect("turns");
    let options = SelectOptions {
        frames: Some(frames),
        turns: Some(turns),
        speaker_pins: crate::speakers::parse_pins(&[
            "speaker_a=left".into(),
            "speaker_b=right".into(),
        ])
        .expect("pins"),
        ..SelectOptions::default()
    };
    let hint = planned_speaker_crop(&project(), &candidate(2, "cam2.mp4"), &options).expect("crop");
    assert_eq!(
        hint.timeline,
        vec![
            (Seconds::from_integer(0), 0.2),
            (Seconds::new(9, 2), 0.2),
            (Seconds::from_integer(5), 0.55),
        ],
        "the outgoing seat holds to 4.5 s, then the window arrives on the newcomer"
    );
}

#[test]
fn turns_use_the_show_clock_of_an_offset_part() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (frames, _) = write_inputs(dir.path());
    let turns = dir.path().join("turns-offset.jsonl");
    std::fs::write(
        &turns,
        "{\"start\":40,\"end\":45,\"speaker\":\"speaker_a\"}\n\
         {\"start\":45,\"end\":50,\"speaker\":\"speaker_b\"}\n",
    )
    .expect("turns");
    let mut project = project();
    // CAM 2's part starts at show 30 s but at zero in its own file.
    project.groups[1].parts[0].group_start = Seconds::from_integer(30);
    let options = SelectOptions {
        frames: Some(frames),
        turns: Some(turns),
        speaker_pins: crate::speakers::parse_pins(&[
            "speaker_a=left".into(),
            "speaker_b=right".into(),
        ])
        .expect("pins"),
        ..SelectOptions::default()
    };
    let hint = planned_speaker_crop(&project, &candidate(2, "cam2.mp4"), &options).expect("crop");
    assert_eq!(
        hint.timeline,
        vec![
            (Seconds::from_integer(0), 0.2),
            (Seconds::new(9, 2), 0.2),
            (Seconds::from_integer(5), 0.55),
        ],
        "show-time turns map back through the part offset"
    );
}

#[test]
fn hostile_turn_order_and_zero_length_turns_are_ignored() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (frames, _) = write_inputs(dir.path());
    let turns = dir.path().join("turns-hostile.jsonl");
    std::fs::write(
        &turns,
        "{\"start\":15,\"end\":20,\"speaker\":\"speaker_b\"}\n\
         {\"start\":10,\"end\":10,\"speaker\":\"speaker_a\"}\n\
         {\"start\":10,\"end\":15,\"speaker\":\"speaker_a\"}\n",
    )
    .expect("turns");
    let options = SelectOptions {
        frames: Some(frames),
        turns: Some(turns),
        speaker_pins: crate::speakers::parse_pins(&[
            "speaker_a=left".into(),
            "speaker_b=right".into(),
        ])
        .expect("pins"),
        ..SelectOptions::default()
    };
    let hint = planned_speaker_crop(&project(), &candidate(2, "cam2.mp4"), &options).expect("crop");
    assert_eq!(
        hint.timeline,
        vec![
            (Seconds::from_integer(0), 0.2),
            (Seconds::new(9, 2), 0.2),
            (Seconds::from_integer(5), 0.55),
        ],
        "turns are sorted and a zero-length turn emits nothing"
    );
}

#[test]
fn a_shared_start_picks_the_longer_turn() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (frames, _) = write_inputs(dir.path());
    let turns = dir.path().join("turns-overlap.jsonl");
    std::fs::write(
        &turns,
        "{\"start\":10,\"end\":12,\"speaker\":\"speaker_a\"}\n\
         {\"start\":10,\"end\":15,\"speaker\":\"speaker_b\"}\n",
    )
    .expect("turns");
    let options = SelectOptions {
        frames: Some(frames),
        turns: Some(turns),
        speaker_pins: crate::speakers::parse_pins(&[
            "speaker_a=left".into(),
            "speaker_b=right".into(),
        ])
        .expect("pins"),
        ..SelectOptions::default()
    };
    let hint = planned_speaker_crop(&project(), &candidate(2, "cam2.mp4"), &options).expect("crop");
    assert_eq!(
        hint.timeline,
        vec![(Seconds::from_integer(0), 0.55)],
        "the longer shared-start turn owns the first frame"
    );
}

#[test]
fn a_short_interjection_returns_to_the_open_turn() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (frames, _) = write_inputs(dir.path());
    let turns = dir.path().join("turns-interjection.jsonl");
    std::fs::write(
        &turns,
        "{\"start\":10,\"end\":13,\"speaker\":\"speaker_a\"}\n\
         {\"start\":10.5,\"end\":11,\"speaker\":\"speaker_b\"}\n",
    )
    .expect("turns");
    let options = SelectOptions {
        frames: Some(frames),
        turns: Some(turns),
        speaker_pins: crate::speakers::parse_pins(&[
            "speaker_a=right".into(),
            "speaker_b=left".into(),
        ])
        .expect("pins"),
        ..SelectOptions::default()
    };
    let mut over_three = candidate(2, "cam2.mp4");
    over_three.end = Seconds::from_integer(13);
    let hint = planned_speaker_crop(&project(), &over_three, &options).expect("crop");
    assert_eq!(
        hint.timeline,
        vec![
            (Seconds::from_integer(0), 0.55),
            (Seconds::new(1, 4), 0.55),
            (Seconds::new(1, 2), 0.2),
            (Seconds::new(3, 4), 0.2),
            (Seconds::from_integer(1), 0.55),
        ],
        "the left interjection ends at 1 s and the window returns to the open right turn"
    );
}

#[test]
fn an_unpinned_side_map_reads_the_shifted_clock() {
    let dir = tempfile::tempdir().expect("temp dir");
    let frames = dir.path().join("frames-clock.json");
    let mut rows = Vec::new();
    for t in 10..=20 {
        // The left mouth is open in file 10–15, the right in 15–20.
        let (left, right) = if t < 15 { (0.30, 0.01) } else { (0.01, 0.30) };
        rows.push(format!(
            r#"{{"cam":2,"t":{t},"faces":[{{"x":0.2,"mar":{left}}},{{"x":0.55,"mar":{right}}}]}}"#
        ));
    }
    std::fs::write(&frames, format!(r#"{{"frames":[{}]}}"#, rows.join(","))).expect("frames");
    let turns = dir.path().join("turns-clock.jsonl");
    std::fs::write(
        &turns,
        "{\"start\":40,\"end\":45,\"speaker\":\"speaker_a\"}\n\
         {\"start\":45,\"end\":50,\"speaker\":\"speaker_b\"}\n",
    )
    .expect("turns");
    let mut project = project();
    // CAM 2's part starts at show 30 s but at zero in its own file; the
    // frames are on the file clock, the turns on the show clock.
    project.groups[1].parts[0].group_start = Seconds::from_integer(30);
    let options = SelectOptions {
        frames: Some(frames),
        turns: Some(turns),
        ..SelectOptions::default()
    };
    let hint = planned_speaker_crop(&project, &candidate(2, "cam2.mp4"), &options).expect("crop");
    assert_eq!(
        hint.side,
        Some(Side::Left),
        "the open left mouth in file 10–15 is speaker_a"
    );
    let rounded: Vec<(Seconds, f64)> = hint
        .timeline
        .iter()
        .map(|(at, seat)| (*at, (seat * 1000.0).round() / 1000.0))
        .collect();
    assert_eq!(
        rounded,
        vec![
            (Seconds::from_integer(0), 0.2),
            (Seconds::new(9, 2), 0.2),
            (Seconds::from_integer(5), 0.55),
        ],
        "the side map and the pan both read the shifted clock"
    );
}

#[test]
fn a_silent_head_does_not_preroll_the_first_interjection() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (frames, _) = write_inputs(dir.path());
    let turns = dir.path().join("turns-head.jsonl");
    std::fs::write(
        &turns,
        "{\"start\":15,\"end\":16,\"speaker\":\"speaker_a\"}\n\
         {\"start\":16,\"end\":20,\"speaker\":\"speaker_b\"}\n",
    )
    .expect("turns");
    let options = SelectOptions {
        frames: Some(frames),
        turns: Some(turns),
        speaker_pins: crate::speakers::parse_pins(&[
            "speaker_a=left".into(),
            "speaker_b=right".into(),
        ])
        .expect("pins"),
        ..SelectOptions::default()
    };
    let mut ten_to_twenty = candidate(2, "cam2.mp4");
    ten_to_twenty.start = Seconds::from_integer(10);
    ten_to_twenty.end = Seconds::from_integer(20);
    let hint = planned_speaker_crop(&project(), &ten_to_twenty, &options).expect("crop");
    assert_eq!(
        hint.timeline,
        vec![
            (Seconds::from_integer(0), 0.55),
            (Seconds::new(9, 2), 0.55),
            (Seconds::from_integer(5), 0.2),
            (Seconds::new(11, 2), 0.2),
            (Seconds::from_integer(6), 0.55),
        ],
        "the dominant right seat holds the silent head, then the 1 s left turn"
    );
}

#[test]
fn equal_interval_turns_pick_a_deterministic_seat() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (frames, _) = write_inputs(dir.path());
    let mut timelines = Vec::new();
    for (first, second) in [("speaker_a", "speaker_b"), ("speaker_b", "speaker_a")] {
        let turns = dir.path().join(format!("turns-{first}.jsonl"));
        std::fs::write(
            &turns,
            format!(
                "{{\"start\":10,\"end\":12,\"speaker\":\"{first}\"}}\n\
                 {{\"start\":10,\"end\":12,\"speaker\":\"{second}\"}}\n"
            ),
        )
        .expect("turns");
        let options = SelectOptions {
            frames: Some(frames.clone()),
            turns: Some(turns),
            speaker_pins: crate::speakers::parse_pins(&[
                "speaker_a=left".into(),
                "speaker_b=right".into(),
            ])
            .expect("pins"),
            ..SelectOptions::default()
        };
        let mut ten_to_twelve = candidate(2, "cam2.mp4");
        ten_to_twelve.end = Seconds::from_integer(12);
        let hint = planned_speaker_crop(&project(), &ten_to_twelve, &options).expect("crop");
        timelines.push(hint.timeline);
    }
    assert_eq!(
        timelines[0], timelines[1],
        "the file order cannot flip the seat"
    );
    assert_eq!(
        timelines[0],
        vec![(Seconds::from_integer(0), 0.55)],
        "the larger seat breaks an equal interval tie"
    );
}

#[test]
fn equal_intervals_after_a_silent_head_keep_a_stable_head() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (frames, _) = write_inputs(dir.path());
    let mut timelines = Vec::new();
    for (first, second) in [("speaker_a", "speaker_b"), ("speaker_b", "speaker_a")] {
        let turns = dir.path().join(format!("turns-head-{first}.jsonl"));
        std::fs::write(
            &turns,
            format!(
                "{{\"start\":15,\"end\":17,\"speaker\":\"{first}\"}}\n\
                 {{\"start\":15,\"end\":17,\"speaker\":\"{second}\"}}\n"
            ),
        )
        .expect("turns");
        let options = SelectOptions {
            frames: Some(frames.clone()),
            turns: Some(turns),
            speaker_pins: crate::speakers::parse_pins(&[
                "speaker_a=left".into(),
                "speaker_b=right".into(),
            ])
            .expect("pins"),
            ..SelectOptions::default()
        };
        let mut ten_to_twenty = candidate(2, "cam2.mp4");
        ten_to_twenty.start = Seconds::from_integer(10);
        ten_to_twenty.end = Seconds::from_integer(20);
        let hint = planned_speaker_crop(&project(), &ten_to_twenty, &options).expect("crop");
        timelines.push(hint.timeline);
    }
    assert_eq!(
        timelines[0], timelines[1],
        "the dominant tie and the head seat stay stable when the rows swap"
    );
}

#[test]
fn work_cameras_do_not_take_the_speaker_turns() {
    let turns = vec![(
        Seconds::from_integer(0),
        Seconds::from_integer(1),
        Side::Left,
    )];
    let (side, segments) = crop_side_and_turns(3, 1, Some(Side::Left), &turns);
    assert_eq!(side, None, "a work camera follows the balanced work zone");
    assert!(segments.is_empty(), "turns belong to the face camera");
    let (side, segments) = crop_side_and_turns(1, 1, Some(Side::Left), &turns);
    assert_eq!(side, Some(Side::Left));
    assert_eq!(segments.len(), 1);
}

#[test]
fn an_unconfident_speaker_map_reangles_face_spans_to_visible_work() {
    let dir = tempfile::tempdir().expect("temp dir");
    let frames = dir.path().join("frames.json");
    let mut rows = Vec::new();
    for i in 0..10 {
        rows.push(format!(
            r#"{{"cam":1,"t":{},"faces":[{{"x":0.35,"mar":0.05}},{{"x":0.7,"mar":0.05}}]}}"#,
            10.0 + i as f64 * 0.5
        ));
        rows.push(format!(
            r#"{{"cam":2,"t":{},"material":{{"x":0.5,"frac":0.05}}}}"#,
            10.0 + i as f64 * 0.5
        ));
    }
    std::fs::write(&frames, format!(r#"{{"frames":[{}]}}"#, rows.join(","))).expect("frames");
    let options = SelectOptions {
        angles: true,
        frames: Some(frames),
        face_cam: 1,
        work_cams: [2, 3],
        ..SelectOptions::default()
    };
    let angles = vec![AngleSpan {
        asset: 1,
        asset_name: "cam1.mp4".into(),
        start: Seconds::from_integer(10),
        end: Seconds::from_integer(15),
    }];
    let out = reangle_face_without_seat(&project(), &candidate(1, "cam1.mp4"), angles, &options)
        .expect("re-angle");
    assert_eq!(out[0].asset, 2, "unsteered face span moves to visible work");
}

#[test]
fn an_unconfident_face_span_stays_when_work_is_not_visible() {
    let dir = tempfile::tempdir().expect("temp dir");
    let frames = dir.path().join("frames.json");
    let mut rows = Vec::new();
    for i in 0..10 {
        rows.push(format!(
            r#"{{"cam":1,"t":{},"faces":[{{"x":0.35,"mar":0.05}},{{"x":0.7,"mar":0.05}}]}}"#,
            10.0 + i as f64 * 0.5
        ));
        rows.push(format!(r#"{{"cam":2,"t":{}}}"#, 10.0 + i as f64 * 0.5));
    }
    std::fs::write(&frames, format!(r#"{{"frames":[{}]}}"#, rows.join(","))).expect("frames");
    let options = SelectOptions {
        angles: true,
        frames: Some(frames),
        face_cam: 1,
        work_cams: [2, 3],
        ..SelectOptions::default()
    };
    let angles = vec![AngleSpan {
        asset: 1,
        asset_name: "cam1.mp4".into(),
        start: Seconds::from_integer(10),
        end: Seconds::from_integer(15),
    }];
    let out = reangle_face_without_seat(&project(), &candidate(1, "cam1.mp4"), angles, &options)
        .expect("re-angle");
    assert_eq!(out[0].asset, 1, "no visible work keeps the face span");
}
