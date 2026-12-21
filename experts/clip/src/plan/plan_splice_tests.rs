//! Composite program-cut fallback splice tests.

use crate::candidate::{Candidate, CandidateMoment, CandidateSource, SelectOptions};
use nle_core::timeline::{Clip, Segment};
use nle_core::{Asset, MediaGroup, MediaPart, Project, Seconds, TrackKind};

#[test]
fn a_composite_following_program_cuts_reconciles_a_same_camera_splice() {
    let mut project = Project::new();
    project.fps = Some(Seconds::from_integer(30));
    for id in 1..=3 {
        project.media.push(Asset {
            id,
            path: format!("cam{id}.mp4").into(),
            probe: nle_core::testing::Probe::new().duration("60").build(),
        });
        project.groups.push(MediaGroup::new(
            id,
            format!("CAM {id}"),
            vec![MediaPart {
                asset: id,
                group_start: Seconds::from_integer(0),
                file_start: Seconds::from_integer(0),
                duration: Seconds::from_integer(60),
            }],
        ));
    }
    project
        .active_sequence_mut()
        .timeline
        .add_track(TrackKind::Video);
    project
        .active_sequence_mut()
        .timeline
        .video_track_mut()
        .expect("video track")
        .segments = vec![
        Segment::Clip(Clip::new(
            1,
            2,
            Seconds::from_integer(0),
            Seconds::from_integer(10),
        )),
        Segment::Clip(Clip::new(
            2,
            1,
            Seconds::from_integer(10),
            Seconds::from_integer(15),
        )),
        Segment::Clip(Clip::new(
            3,
            2,
            Seconds::from_integer(15),
            Seconds::from_integer(20),
        )),
        Segment::Clip(Clip::new(
            4,
            1,
            Seconds::from_integer(20),
            Seconds::from_integer(25),
        )),
    ];
    let candidate = Candidate {
        asset: 1,
        asset_name: "cam1.mp4".into(),
        start: Seconds::from_integer(10),
        end: Seconds::from_integer(25),
        moments: vec![
            CandidateMoment {
                start: Seconds::from_integer(10),
                end: Seconds::from_integer(15),
            },
            CandidateMoment {
                start: Seconds::from_integer(20),
                end: Seconds::from_integer(25),
            },
        ],
        words: Vec::new(),
        score: 1,
        rationale: String::new(),
        source: CandidateSource::Selection,
    };
    let options = SelectOptions {
        angles: true,
        ..SelectOptions::default()
    };
    let out = crate::plan::composite_angles(&project, &candidate, &options).expect("plan");
    assert_eq!(out.len(), 2, "{out:?}");
    assert_eq!(
        out[0].asset, 1,
        "the first moment keeps live CAM 1: {out:?}"
    );
    assert_eq!(
        out[1].asset, 2,
        "program-cut fallback splice must not repeat the same camera: {out:?}"
    );
}
