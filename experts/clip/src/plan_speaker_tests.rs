//! Speaker-aware crop wiring: a confident side resolves to the candidate camera's seat.

use super::*;
use crate::candidate::CandidateSource;
use crate::subjects::{Seats, Subjects};
use nle_core::media::{RawFormat, RawProbe, RawStream};
use nle_core::{Asset, MediaGroup, MediaPart, Project};

fn asset(id: u32, name: &str) -> Asset {
    Asset {
        id,
        path: name.into(),
        probe: RawProbe {
            streams: vec![RawStream {
                index: 0,
                codec_type: Some("video".into()),
                width: Some(320),
                height: Some(240),
                r_frame_rate: Some("30/1".into()),
                ..RawStream::default()
            }],
            format: RawFormat {
                duration: Some("60".into()),
                ..RawFormat::default()
            },
        },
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
