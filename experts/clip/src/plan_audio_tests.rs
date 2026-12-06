//! Plan tests for the derived clip's follower tracks and mic composition.

use super::tests::{candidate, project_with_pasted_clip};
use super::*;
use nle_core::media::{RawFormat, RawProbe, RawStream};
use nle_core::timeline::Segment;
use nle_core::{Action, Asset, Clip, Project, Seconds, TrackKind};

/// The pasted video fixture plus a mic split into two contiguous parts.
fn project_with_split_mic() -> Project {
    let mut project = project_with_pasted_clip();
    for (id, path) in [(2, "mic_1.wav"), (3, "mic_2.wav")] {
        project.media.push(Asset {
            id,
            path: path.into(),
            probe: RawProbe {
                streams: vec![RawStream {
                    index: 0,
                    codec_type: Some("audio".into()),
                    sample_rate: Some("48000".into()),
                    channels: Some(2),
                    ..RawStream::default()
                }],
                format: RawFormat {
                    duration: Some("30".into()),
                    ..RawFormat::default()
                },
            },
        });
    }
    let audio_track = project
        .active_sequence_mut()
        .timeline
        .add_track(TrackKind::Audio);
    let mut document = nle_core::Document::new(project);
    let mut register = None;
    for (id, asset, at, start, end) in [
        (
            2,
            2,
            0.0,
            Seconds::from_integer(10),
            Seconds::from_integer(11),
        ),
        (
            3,
            3,
            1.0,
            Seconds::from_integer(20),
            Seconds::from_integer(21),
        ),
    ] {
        document
            .edit(
                &Action::Paste {
                    track: audio_track,
                    at,
                    ripple: false,
                    segment: Some(Segment::Clip(Clip::new(id, asset, start, end))),
                },
                0.0,
                &mut register,
            )
            .expect("paste a mic part");
    }
    document.project().clone()
}

#[test]
fn a_split_mic_contributes_one_part_per_overlapping_clip() {
    let project = project_with_split_mic();
    let plan = build_plan(&project, candidate()).expect("plan");
    let audio = plan.audio.as_ref().expect("the split mic is planned");
    assert_eq!(
        audio.track, 2,
        "the fixture's empty video track stays in place"
    );
    let parts: Vec<_> = audio
        .parts
        .iter()
        .map(|part| {
            (
                part.asset,
                part.source_start,
                part.source_end,
                part.timeline_start,
                part.timeline_end,
            )
        })
        .collect();
    assert_eq!(
        parts,
        vec![
            (
                2,
                Seconds::from_integer(10),
                Seconds::from_integer(11),
                Seconds::from_integer(0),
                Seconds::from_integer(1),
            ),
            (
                3,
                Seconds::from_integer(20),
                Seconds::from_integer(21),
                Seconds::from_integer(1),
                Seconds::from_integer(2),
            ),
        ],
        "each part keeps its own source clock and derived offset"
    );
    let pastes: Vec<_> = plan
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Paste {
                at,
                segment: Some(Segment::Clip(clip)),
                ..
            } if clip.asset == 2 || clip.asset == 3 => {
                Some((clip.asset, *at, clip.asset_in, clip.asset_out))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        pastes,
        vec![
            (2, 0.0, Seconds::from_integer(10), Seconds::from_integer(11)),
            (3, 1.0, Seconds::from_integer(20), Seconds::from_integer(21)),
        ]
    );
}

#[test]
fn a_candidate_outside_its_base_clip_is_refused_not_guessed() {
    let mut outside = candidate();
    outside.start = Seconds::from_integer(0);
    let error = build_plan(&project_with_split_mic(), outside).expect_err("no covering clip");
    assert!(matches!(error, Error::AudioMapping), "{error:?}");
}

#[test]
fn a_mic_gap_under_the_candidate_is_refused() {
    let mut project = project_with_split_mic();
    let audio = project
        .active_sequence()
        .timeline
        .tracks
        .iter()
        .position(|track| track.kind == TrackKind::Audio)
        .expect("the audio track");
    // Replace the second part's head with a gap, leaving a silent hole.
    project.active_sequence_mut().timeline.tracks[audio].segments[1] =
        Segment::Gap(nle_core::timeline::Gap {
            duration: Seconds::new(1, 2),
        });
    let error = build_plan(&project, candidate()).expect_err("a silent hole");
    assert!(
        matches!(error, Error::AudioCoverage { track } if track == audio),
        "{error:?}"
    );
}
