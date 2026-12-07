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
fn a_candidate_outside_its_base_clip_is_refused_when_the_mic_does_not_start_at_zero() {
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

fn applied(project: &Project, plan: &ClipPlan) -> Project {
    let mut document = nle_core::Document::new(project.clone());
    let mut register = None;
    document
        .apply_intent(
            Some(&plan.sequence_plan),
            plan.target_sequence,
            &plan.actions,
            &[],
            0.0,
            &mut register,
        )
        .expect("apply the plan");
    document.project().clone()
}

fn with_base_speed(project: &mut Project, speed: Seconds) {
    let Segment::Clip(clip) = &mut project.active_sequence_mut().timeline.tracks[0].segments[0]
    else {
        panic!("the fixture base is a clip");
    };
    clip.speed = speed;
}

#[test]
fn a_speed_conformed_base_retimes_the_mic_to_the_same_length() {
    let mut project = project_with_split_mic();
    with_base_speed(&mut project, Seconds::from_integer(2));
    let plan = build_plan(&project, candidate()).expect("plan");
    let audio = plan.audio.as_ref().expect("the mic is planned");
    assert_eq!(audio.parts.len(), 1, "{:?}", audio.parts);
    let part = &audio.parts[0];
    assert_eq!(part.speed, Seconds::new(1, 2));
    assert_eq!(part.source_start, Seconds::from_integer(10));
    assert_eq!(part.source_end, Seconds::from_integer(11));
    assert_eq!(part.timeline_start, Seconds::from_integer(0));
    assert_eq!(part.timeline_end, Seconds::from_integer(2));

    let applied = applied(&project, &plan);
    let sequence = applied.active_sequence();
    assert_eq!(
        sequence.timeline.tracks[plan.track].end(),
        Seconds::from_integer(2)
    );
    let mic = &sequence.timeline.tracks[audio.track];
    assert_eq!(mic.end(), Seconds::from_integer(2));
}

#[test]
fn an_off_grid_candidate_reports_the_applied_mic_ranges() {
    let project = project_with_split_mic();
    let mut off_grid = candidate();
    off_grid.start = Seconds::new(51, 100);
    let plan = build_plan(&project, off_grid).expect("plan");
    let audio = plan.audio.as_ref().expect("the mic is planned");
    assert_eq!(audio.parts.len(), 2, "{:?}", audio.parts);

    let applied = applied(&project, &plan);
    let sequence = applied.active_sequence();
    let mic = &sequence.timeline.tracks[audio.track];
    let video_end = sequence.timeline.tracks[plan.track].end();
    for (index, part) in audio.parts.iter().enumerate() {
        let Segment::Clip(clip) = &mic.segments[index] else {
            panic!("the applied mic is clips: {:?}", mic.segments);
        };
        assert_eq!(clip.asset, part.asset);
        assert_eq!(clip.asset_in, part.source_start);
        assert_eq!(clip.asset_out, part.source_end);
        assert_eq!(clip.speed, part.speed);
        assert_eq!(mic.start_of(index), part.timeline_start);
        assert_eq!(mic.start_of(index) + clip.duration(), part.timeline_end);
    }
    assert_eq!(
        audio.parts.last().expect("a part").timeline_end,
        video_end,
        "the reported mic covers the applied video"
    );
}

#[test]
fn two_audio_tracks_are_refused_not_guessed() {
    let mut project = project_with_split_mic();
    let second = project
        .active_sequence_mut()
        .timeline
        .add_track(TrackKind::Audio);
    project.active_sequence_mut().timeline.tracks[second]
        .segments
        .push(Segment::Clip(Clip::new(
            20,
            2,
            Seconds::from_integer(0),
            Seconds::from_integer(1),
        )));
    let error = build_plan(&project, candidate()).expect_err("two mic tracks");
    assert!(
        matches!(error, Error::AudioAmbiguous { tracks: 2 }),
        "{error:?}"
    );
}

fn project_with_three_part_conformed_mic() -> Project {
    let mut project = project_with_pasted_clip();
    project.media.push(Asset {
        id: 2,
        path: "mic.wav".into(),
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
    let Segment::Clip(base) = &mut project.active_sequence_mut().timeline.tracks[0].segments[0]
    else {
        panic!("the base is a clip");
    };
    base.asset_in = Seconds::from_integer(0);
    base.asset_out = Seconds::from_integer(3);
    base.speed = Seconds::new(5, 4);
    let audio = project
        .active_sequence_mut()
        .timeline
        .add_track(TrackKind::Audio);
    let track = &mut project.active_sequence_mut().timeline.tracks[audio];
    for (id, start, end) in [
        (2, Seconds::from_integer(0), Seconds::new(25, 30)),
        (3, Seconds::new(25, 30), Seconds::new(50, 30)),
        (4, Seconds::new(50, 30), Seconds::new(90, 30)),
    ] {
        track
            .segments
            .push(Segment::Clip(Clip::new(id, 2, start, end)));
    }
    project
}

#[test]
fn a_conformed_base_with_a_three_part_mic_is_not_refused() {
    let project = project_with_three_part_conformed_mic();
    let mut source = candidate();
    source.start = Seconds::from_integer(1);
    source.end = Seconds::from_integer(3);
    let plan = build_plan(&project, source).expect("the mic covers the window");
    let audio = plan.audio.as_ref().expect("the mic is planned");
    assert_eq!(audio.parts.len(), 3, "{:?}", audio.parts);
    let applied = applied(&project, &plan);
    let sequence = applied.active_sequence();
    let video_end = sequence.timeline.tracks[plan.track].end();
    assert_eq!(video_end, Seconds::from_integer(2));
    assert_eq!(sequence.timeline.tracks[audio.track].end(), video_end);
    assert_eq!(audio.parts.last().expect("a part").timeline_end, video_end);
}

#[test]
fn a_sub_frame_head_overlap_is_dropped_not_pasted_alone() {
    let mut project = project_with_split_mic();
    let audio = project
        .active_sequence()
        .timeline
        .tracks
        .iter()
        .position(|track| track.kind == TrackKind::Audio)
        .expect("the audio track");
    let Segment::Clip(head) = &project.active_sequence().timeline.tracks[audio].segments[0] else {
        panic!("the fixture mic starts with a clip");
    };
    let (id, asset_in, asset_out) = (head.id, head.asset_in, head.asset_out);
    project.active_sequence_mut().timeline.tracks[audio].segments[0] =
        Segment::Clip(Clip::new(id, 2, asset_in, asset_out + Seconds::new(1, 300)));
    let mut source = candidate();
    source.start = Seconds::new(3, 2);
    source.end = Seconds::new(5, 2);
    let plan = build_plan(&project, source).expect("the sliver is dropped");
    let audio = plan.audio.as_ref().expect("the mic is planned");
    assert_eq!(audio.parts.len(), 1, "{:?}", audio.parts);
    assert_eq!(audio.parts[0].timeline_start, Seconds::from_integer(0));
    assert_eq!(audio.parts[0].timeline_end, Seconds::from_integer(1));
    let pastes = plan
        .actions
        .iter()
        .filter(|action| matches!(action, Action::Paste { track, .. } if *track == audio.track))
        .count();
    assert_eq!(pastes, audio.parts.len(), "actions and parts agree");
    let applied = applied(&project, &plan);
    assert_eq!(
        applied.active_sequence().timeline.tracks[audio.track].end(),
        Seconds::from_integer(1)
    );
}

#[test]
fn an_old_plan_schema_is_named_before_missing_fields() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("plan.json");
    std::fs::write(&path, br#"{"schema":"clip.plan/5"}"#).expect("write an old plan");
    let error = crate::audit_file(&path, None, None, 1).expect_err("old schema");
    let text = error.to_string();
    assert!(
        text.contains("clip.plan/5") && text.contains(crate::plan::PLAN_SCHEMA),
        "{text}"
    );
}

#[test]
fn a_window_across_a_base_cut_uses_the_mic_session_clock() {
    let mut project = project_with_pasted_clip();
    project.media[0].probe.format.duration = Some("10".into());
    let Segment::Clip(base) = &mut project.active_sequence_mut().timeline.tracks[0].segments[0]
    else {
        panic!("the base is a clip");
    };
    base.asset_in = Seconds::from_integer(0);
    base.asset_out = Seconds::from_integer(2);
    project.media.push(Asset {
        id: 2,
        path: "mic.wav".into(),
        probe: RawProbe {
            streams: vec![RawStream {
                index: 0,
                codec_type: Some("audio".into()),
                sample_rate: Some("48000".into()),
                channels: Some(2),
                ..RawStream::default()
            }],
            format: RawFormat {
                duration: Some("10".into()),
                ..RawFormat::default()
            },
        },
    });
    let audio = project
        .active_sequence_mut()
        .timeline
        .add_track(TrackKind::Audio);
    project.active_sequence_mut().timeline.tracks[audio].segments = vec![Segment::Clip(Clip::new(
        2,
        2,
        Seconds::from_integer(0),
        Seconds::from_integer(10),
    ))];
    let mut outside = candidate();
    outside.start = Seconds::from_integer(5);
    outside.end = Seconds::from_integer(7);
    let plan = build_plan(&project, outside).expect("the mic shares the session clock");
    let part = &plan.audio.as_ref().expect("audio").parts[0];
    assert_eq!(part.source_start, Seconds::from_integer(5));
    assert_eq!(part.source_end, Seconds::from_integer(7));
    assert_eq!(part.timeline_start, Seconds::from_integer(0));
    assert_eq!(part.timeline_end, Seconds::from_integer(2));

    let applied = applied(&project, &plan);
    let mic = &applied.active_sequence().timeline.tracks[part_track(&plan)];
    assert_eq!(mic.end(), Seconds::from_integer(2));
    let Segment::Clip(clip) = &mic.segments[0] else {
        panic!("the applied mic is a clip");
    };
    assert_eq!(clip.asset_in, Seconds::from_integer(5));
    assert_eq!(clip.asset_out, Seconds::from_integer(7));
}

fn part_track(plan: &ClipPlan) -> usize {
    plan.audio.as_ref().expect("audio").track
}

#[test]
fn a_window_in_a_later_part_uses_the_part_offset() {
    let mut project = project_with_pasted_clip();
    // Replace the base with a gap + CAM part 2 (source 0..4) and put the part
    // at show time 30: a candidate at source 5–7 is off the base track.
    project.media[0].probe.format.duration = Some("10".into());
    project.media[0].id = 1;
    project.active_sequence_mut().timeline.tracks[0].segments = vec![
        Segment::Gap(nle_core::timeline::Gap {
            duration: Seconds::from_integer(30),
        }),
        Segment::Clip(Clip::new(
            1,
            1,
            Seconds::from_integer(0),
            Seconds::from_integer(4),
        )),
    ];
    project.groups.push(nle_core::MediaGroup {
        id: 1,
        name: "CAM 2".into(),
        parts: vec![nle_core::MediaPart {
            asset: 1,
            group_start: Seconds::from_integer(32),
            file_start: Seconds::from_integer(2),
            duration: Seconds::from_integer(8),
        }],
    });
    project.media.push(Asset {
        id: 3,
        path: "mic.wav".into(),
        probe: RawProbe {
            streams: vec![RawStream {
                index: 0,
                codec_type: Some("audio".into()),
                sample_rate: Some("48000".into()),
                channels: Some(2),
                ..RawStream::default()
            }],
            format: RawFormat {
                duration: Some("100".into()),
                ..RawFormat::default()
            },
        },
    });
    let audio = project
        .active_sequence_mut()
        .timeline
        .add_track(TrackKind::Audio);
    project.active_sequence_mut().timeline.tracks[audio].segments = vec![Segment::Clip(Clip::new(
        3,
        3,
        Seconds::from_integer(0),
        Seconds::from_integer(100),
    ))];
    let mut candidate = candidate();
    candidate.asset = 1;
    candidate.start = Seconds::from_integer(5);
    candidate.end = Seconds::from_integer(7);
    let plan = build_plan(&project, candidate).expect("the part offset maps the mic");
    let part = &plan.audio.as_ref().expect("audio").parts[0];
    assert_eq!(part.source_start, Seconds::from_integer(35));
    assert_eq!(part.source_end, Seconds::from_integer(37));
    assert_eq!(part.timeline_start, Seconds::from_integer(0));
    assert_eq!(part.timeline_end, Seconds::from_integer(2));
}

#[test]
fn a_grouped_asset_without_a_part_is_refused() {
    let mut project = project_with_pasted_clip();
    project.media.push(Asset {
        id: 2,
        path: "mic.wav".into(),
        probe: RawProbe {
            streams: vec![RawStream {
                index: 0,
                codec_type: Some("audio".into()),
                sample_rate: Some("48000".into()),
                channels: Some(2),
                ..RawStream::default()
            }],
            format: RawFormat {
                duration: Some("100".into()),
                ..RawFormat::default()
            },
        },
    });
    project.groups.push(nle_core::MediaGroup {
        id: 1,
        name: "CAM 2".into(),
        parts: vec![nle_core::MediaPart {
            asset: 2,
            group_start: Seconds::from_integer(0),
            file_start: Seconds::from_integer(0),
            duration: Seconds::from_integer(10),
        }],
    });
    let audio = project
        .active_sequence_mut()
        .timeline
        .add_track(TrackKind::Audio);
    project.active_sequence_mut().timeline.tracks[audio].segments = vec![Segment::Clip(Clip::new(
        2,
        2,
        Seconds::from_integer(0),
        Seconds::from_integer(100),
    ))];
    let mut candidate = candidate();
    candidate.start = Seconds::from_integer(5);
    candidate.end = Seconds::from_integer(7);
    let error = build_plan(&project, candidate).expect_err("asset 1 has no part");
    assert!(matches!(error, Error::AudioMapping), "{error:?}");
}

#[test]
fn two_part_offsets_for_one_asset_are_refused_not_guessed() {
    let mut project = project_with_pasted_clip();
    project.media[0].probe.format.duration = Some("10".into());
    for (id, group_start) in [(1, 0), (2, 30)] {
        project.groups.push(nle_core::MediaGroup {
            id,
            name: format!("CAM {id}"),
            parts: vec![nle_core::MediaPart {
                asset: 1,
                group_start: Seconds::from_integer(group_start),
                file_start: Seconds::from_integer(0),
                duration: Seconds::from_integer(10),
            }],
        });
    }
    project.media.push(Asset {
        id: 3,
        path: "mic.wav".into(),
        probe: RawProbe {
            streams: vec![RawStream {
                index: 0,
                codec_type: Some("audio".into()),
                sample_rate: Some("48000".into()),
                channels: Some(2),
                ..RawStream::default()
            }],
            format: RawFormat {
                duration: Some("100".into()),
                ..RawFormat::default()
            },
        },
    });
    let audio = project
        .active_sequence_mut()
        .timeline
        .add_track(TrackKind::Audio);
    project.active_sequence_mut().timeline.tracks[audio].segments = vec![Segment::Clip(Clip::new(
        3,
        3,
        Seconds::from_integer(0),
        Seconds::from_integer(100),
    ))];
    let mut candidate = candidate();
    candidate.start = Seconds::from_integer(5);
    candidate.end = Seconds::from_integer(7);
    let error = build_plan(&project, candidate).expect_err("two offsets");
    assert!(matches!(error, Error::AudioMapping), "{error:?}");
}

#[test]
fn an_off_air_window_uses_the_asset_shared_offset() {
    let mut project = project_with_pasted_clip();
    project.media[0].probe.format.duration = Some("10".into());
    project.groups.push(nle_core::MediaGroup {
        id: 1,
        name: "CAM 2".into(),
        parts: vec![nle_core::MediaPart {
            asset: 1,
            group_start: Seconds::from_integer(30),
            file_start: Seconds::from_integer(0),
            duration: Seconds::from_integer(4),
        }],
    });
    project.media.push(Asset {
        id: 3,
        path: "mic.wav".into(),
        probe: RawProbe {
            streams: vec![RawStream {
                index: 0,
                codec_type: Some("audio".into()),
                sample_rate: Some("48000".into()),
                channels: Some(2),
                ..RawStream::default()
            }],
            format: RawFormat {
                duration: Some("100".into()),
                ..RawFormat::default()
            },
        },
    });
    let audio = project
        .active_sequence_mut()
        .timeline
        .add_track(TrackKind::Audio);
    project.active_sequence_mut().timeline.tracks[audio].segments = vec![Segment::Clip(Clip::new(
        3,
        3,
        Seconds::from_integer(0),
        Seconds::from_integer(100),
    ))];
    let mut candidate = candidate();
    candidate.start = Seconds::from_integer(5);
    candidate.end = Seconds::from_integer(7);
    let plan = build_plan(&project, candidate).expect("the off-air window keeps the clock");
    let part = &plan.audio.as_ref().expect("audio").parts[0];
    assert_eq!(part.source_start, Seconds::from_integer(35));
    assert_eq!(part.source_end, Seconds::from_integer(37));
}

#[test]
fn a_group_less_off_base_candidate_uses_the_clip_origin_for_the_mic_clock() {
    let mut project = project_with_pasted_clip();
    project.media[0].probe.format.duration = Some("10".into());
    let Segment::Clip(base) = &mut project.active_sequence_mut().timeline.tracks[0].segments[0]
    else {
        panic!("the base is a clip");
    };
    // The base clip is 2–4 at show zero, so the candidate 5–7 is off the
    // base track; its file clock still shifts by the base origin -2, putting
    // the mic window at 3–5 on the zero-based show clock.
    base.asset_in = Seconds::from_integer(2);
    base.asset_out = Seconds::from_integer(4);
    project.media.push(Asset {
        id: 2,
        path: "mic.wav".into(),
        probe: RawProbe {
            streams: vec![RawStream {
                index: 0,
                codec_type: Some("audio".into()),
                sample_rate: Some("48000".into()),
                channels: Some(2),
                ..RawStream::default()
            }],
            format: RawFormat {
                duration: Some("10".into()),
                ..RawFormat::default()
            },
        },
    });
    let audio = project
        .active_sequence_mut()
        .timeline
        .add_track(TrackKind::Audio);
    project.active_sequence_mut().timeline.tracks[audio].segments = vec![Segment::Clip(Clip::new(
        2,
        2,
        Seconds::from_integer(0),
        Seconds::from_integer(10),
    ))];
    let mut inside = candidate();
    inside.start = Seconds::from_integer(5);
    inside.end = Seconds::from_integer(7);
    let plan = build_plan(&project, inside).expect("the base origin maps the mic clock");
    let part = &plan.audio.as_ref().expect("audio").parts[0];
    assert_eq!(part.source_start, Seconds::from_integer(3));
    assert_eq!(part.source_end, Seconds::from_integer(5));
    assert_eq!(part.timeline_start, Seconds::from_integer(0));
    assert_eq!(part.timeline_end, Seconds::from_integer(2));
}

#[test]
fn a_composite_splices_the_moments_and_their_audio() {
    let project = project_with_split_mic();
    let mut candidate = candidate();
    candidate.start = Seconds::new(1, 2);
    candidate.end = Seconds::from_integer(2);
    candidate.moments = vec![
        crate::candidate::CandidateMoment {
            start: Seconds::new(1, 2),
            end: Seconds::from_integer(1),
        },
        crate::candidate::CandidateMoment {
            start: Seconds::new(3, 2),
            end: Seconds::from_integer(2),
        },
    ];
    let plan = build_plan(&project, candidate.clone()).expect("composite plan");

    let pastes: Vec<_> = plan
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Paste {
                track: 0,
                at,
                segment: Some(Segment::Clip(clip)),
                ..
            } => Some((*at, clip.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(pastes.len(), 2, "{:?}", plan.actions);
    assert!((pastes[0].0 - 0.0).abs() < 1e-9);
    assert_eq!(pastes[0].1.asset_in, Seconds::new(1, 2));
    assert_eq!(pastes[0].1.asset_out, Seconds::from_integer(1));
    assert!((pastes[1].0 - 0.5).abs() < 1e-9);
    assert_eq!(pastes[1].1.asset_in, Seconds::new(3, 2));
    assert_eq!(pastes[1].1.asset_out, Seconds::from_integer(2));

    let audio = plan.audio.as_ref().expect("the moments' mic");
    assert_eq!(audio.parts.len(), 2, "{:?}", audio.parts);
    assert_eq!(audio.parts[0].source_start, Seconds::from_integer(10));
    assert_eq!(audio.parts[0].source_end, Seconds::new(21, 2));
    assert_eq!(audio.parts[0].timeline_start, Seconds::from_integer(0));
    assert_eq!(audio.parts[0].timeline_end, Seconds::new(1, 2));
    assert_eq!(audio.parts[1].source_start, Seconds::from_integer(20));
    assert_eq!(audio.parts[1].source_end, Seconds::new(41, 2));
    assert_eq!(audio.parts[1].timeline_start, Seconds::new(1, 2));
    assert_eq!(audio.parts[1].timeline_end, Seconds::from_integer(1));

    let applied = applied(&project, &plan);
    let sequence = applied.active_sequence();
    assert_eq!(sequence.timeline.end(), Seconds::from_integer(1));
    assert_eq!(
        sequence.timeline.tracks[audio.track].end(),
        Seconds::from_integer(1),
        "the gap between moments is not in the audio"
    );
}

#[test]
fn a_composite_uses_one_crop_track_per_span() {
    let project = project_with_split_mic();
    let mut candidate = candidate();
    candidate.start = Seconds::new(1, 2);
    candidate.end = Seconds::from_integer(2);
    candidate.moments = vec![
        crate::candidate::CandidateMoment {
            start: Seconds::new(1, 2),
            end: Seconds::from_integer(1),
        },
        crate::candidate::CandidateMoment {
            start: Seconds::new(3, 2),
            end: Seconds::from_integer(2),
        },
    ];
    let key = |x: f64| nle_core::timeline::CropKey {
        at: Seconds::from_integer(0),
        x,
        y: 0.0,
        w: 31.640_625,
        h: 100.0,
        ease: nle_core::timeline::Ease::Linear,
    };
    let span_keys = vec![vec![key(10.0)], vec![key(40.0)]];
    let plan = crate::plan_build::build_plan_with_span_keys_aspect(
        &project,
        candidate,
        Vec::new(),
        Vec::new(),
        &span_keys,
        Aspect::Portrait,
    )
    .expect("a portrait composite plan");
    let xs: Vec<f64> = plan
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::AddEffect {
                effect: nle_core::timeline::Effect::Crop { keys, .. },
                ..
            } => Some(keys[0].x),
            _ => None,
        })
        .collect();
    assert_eq!(xs, vec![10.0, 40.0], "{:?}", plan.actions);
}
