//! Speaker-aware crop wiring: a confident side resolves to the show seat.

use super::*;
use crate::candidate::CandidateSource;
use nle_core::media::{RawFormat, RawProbe, RawStream};
use nle_core::{Asset, MediaGroup, MediaPart, Project};

fn project() -> Project {
    let mut project = Project::new();
    project.media.push(Asset {
        id: 1,
        path: "cam_a.mp4".into(),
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
    });
    project.groups.push(MediaGroup::new(
        1,
        "CAM 1",
        vec![MediaPart {
            asset: 1,
            group_start: Seconds::from_integer(0),
            file_start: Seconds::from_integer(0),
            duration: Seconds::from_integer(60),
        }],
    ));
    project
}

fn candidate() -> Candidate {
    Candidate {
        source: CandidateSource::Deterministic,
        asset: 1,
        asset_name: "cam_a.mp4".into(),
        start: Seconds::from_integer(10),
        end: Seconds::from_integer(20),
        words: Vec::new(),
        score: 1,
        rationale: String::new(),
    }
}

#[test]
fn a_confident_speaker_side_maps_to_the_camera_seat() {
    let dir = tempfile::tempdir().expect("temp dir");
    let frames = dir.path().join("frames.json");
    let rows: Vec<String> = (0..5)
        .map(|i| {
            format!(
                r#"{{"cam":1,"t":{i},"faces":[{{"x":0.35,"mar":0.05}},{{"x":0.7,"mar":0.05}}]}}"#
            )
        })
        .collect();
    std::fs::write(&frames, format!(r#"{{"frames":[{}]}}"#, rows.join(","))).expect("frames");
    let turns = dir.path().join("turns.jsonl");
    std::fs::write(&turns, r#"{"start":10,"end":20,"speaker":"speaker_0"}"#).expect("turns");
    let options = SelectOptions {
        frames: Some(frames),
        turns: Some(turns),
        speaker_pins: crate::speakers::parse_pins(&["speaker_0=right".into()]).expect("pins"),
        ..SelectOptions::default()
    };
    let (side, seat) = planned_speaker_crop(&project(), &candidate(), &options).expect("crop");
    assert_eq!(side, Some(Side::Right));
    assert_eq!(seat, Some(0.7));
}
