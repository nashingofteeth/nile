use super::*;
use crate::angles::plan_angles;
use crate::candidate::{Candidate, CandidateSource};
use nle_core::media::{RawFormat, RawProbe, RawStream};
use nle_core::timeline::{Clip, Segment, TrackKind};
use nle_core::{Asset, MediaGroup, MediaPart, Project};

fn asset(id: u32, name: &str, seconds: u32) -> Asset {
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
                duration: Some(seconds.to_string()),
                ..RawFormat::default()
            },
        },
    }
}

fn part(asset: u32, group: i64, file: i64, duration: i64) -> MediaPart {
    MediaPart {
        asset,
        group_start: Seconds::from_integer(group),
        file_start: Seconds::from_integer(file),
        duration: Seconds::from_integer(duration),
    }
}

fn fixture() -> Project {
    let mut project = Project::new();
    project.active_sequence_mut().fps = Some(Seconds::from_integer(30));
    project.media.push(asset(1, "cam_a.mp4", 60));
    project.media.push(asset(2, "cam_b.mp4", 60));
    project
        .groups
        .push(MediaGroup::new(1, "CAM 1", vec![part(1, 0, 0, 60)]));
    project
        .groups
        .push(MediaGroup::new(2, "CAM 2", vec![part(2, 0, 0, 60)]));
    project
        .active_sequence_mut()
        .timeline
        .add_track(TrackKind::Video);
    project.active_sequence_mut().timeline.tracks[0]
        .segments
        .push(Segment::Clip(Clip::new(
            1,
            1,
            Seconds::from_integer(0),
            Seconds::from_integer(20),
        )));
    project
}

fn candidate() -> Candidate {
    Candidate {
        source: CandidateSource::Selection,
        asset: 1,
        asset_name: "cam_a.mp4".into(),
        start: Seconds::from_integer(2),
        end: Seconds::from_integer(14),
        moments: Vec::new(),
        words: Vec::new(),
        score: 1,
        rationale: "test".into(),
    }
}
fn judge(spans: &[(f64, f64, u32)], best_cam: Option<u32>) -> JudgeReply {
    JudgeReply {
        best_cam,
        spans: spans
            .iter()
            .map(|(start, end, cam)| JudgeSpan {
                start: Some(*start),
                end: Some(*end),
                cam: Some(*cam),
                reason: String::new(),
            })
            .collect(),
        ..JudgeReply::default()
    }
}

#[test]
fn judge_spans_clip_fill_and_merge() {
    let spans = crate::plan::plan_judged_angles(
        &fixture(),
        &candidate(),
        &judge(&[(0.0, 4.0, 2), (6.0, 10.0, 1), (10.0, 16.0, 2)], None),
        Seconds::from_integer(4),
    );
    assert_eq!(spans.len(), 3, "{spans:?}");
    assert_eq!(spans[0].asset, 2);
    assert_eq!(spans[0].start, Seconds::from_integer(2));
    assert_eq!(spans[0].end, Seconds::from_integer(6));
    assert_eq!(spans[1].asset, 1);
    assert_eq!(spans[1].start, Seconds::from_integer(6));
    assert_eq!(spans[1].end, Seconds::from_integer(10));
    assert_eq!(spans[2].asset, 2);
    assert_eq!(spans[2].start, Seconds::from_integer(10));
    assert_eq!(spans[2].end, Seconds::from_integer(14));
}

#[test]
fn best_cam_becomes_one_whole_window_span() {
    let spans = crate::plan::plan_judged_angles(
        &fixture(),
        &candidate(),
        &judge(&[], Some(2)),
        Seconds::from_integer(4),
    );
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].asset, 2);
    assert_eq!(spans[0].start, Seconds::from_integer(2));
    assert_eq!(spans[0].end, Seconds::from_integer(14));
}

#[test]
fn unknown_cameras_and_empty_replies_fall_back() {
    let spans = crate::plan::plan_judged_angles(
        &fixture(),
        &candidate(),
        &judge(&[(2.0, 6.0, 99)], None),
        Seconds::from_integer(4),
    );
    assert!(spans.is_empty(), "{spans:?}");
    let spans = crate::plan::plan_judged_angles(
        &fixture(),
        &candidate(),
        &judge(&[], None),
        Seconds::from_integer(4),
    );
    assert!(spans.is_empty(), "{spans:?}");
}

#[test]
fn a_judge_reply_fixture_reads() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("judge.json");
    std::fs::write(
        &path,
        r#"{"best_cam":3,"confidence":0.62,"reason":"hands",
            "spans":[{"start":265.608,"end":272.048,"cam":3,"reason":"work"}]}"#,
    )
    .expect("judge");
    let reply = read_judge_reply(&path).expect("reply");
    assert_eq!(reply.best_cam, Some(3));
    assert_eq!(reply.spans.len(), 1);
    assert_eq!(reply.spans[0].cam, Some(3));
}

#[test]
fn a_segments_only_reply_is_refused() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("segments.json");
    std::fs::write(&path, r#"{"segments":[{"index":0,"cam":1}]}"#).expect("segments");
    let error = read_judge_reply(&path).expect_err("segments only");
    assert!(error.to_string().contains("segments"), "{error}");
}

#[test]
fn a_short_camera_falls_back_instead_of_truncating() {
    let mut project = fixture();
    project.media[1] = asset(2, "cam_b.mp4", 5);
    let spans = crate::plan::plan_judged_angles(
        &project,
        &candidate(),
        &judge(&[(2.0, 14.0, 2)], None),
        Seconds::from_integer(4),
    );
    assert!(spans.is_empty(), "{spans:?}");
    let spans = crate::plan::plan_judged_angles(
        &project,
        &candidate(),
        &judge(&[], Some(2)),
        Seconds::from_integer(4),
    );
    assert!(spans.is_empty(), "{spans:?}");
}

#[test]
fn a_short_camera_still_lands_on_the_frame_grid() {
    let mut project = fixture();
    project.media[1].probe.format.duration = Some("5.02".into());
    let mut short = candidate();
    short.end = Seconds::new(251, 50);
    let spans = crate::plan::plan_judged_angles(
        &project,
        &short,
        &judge(&[(2.0, 5.02, 2)], None),
        Seconds::from_integer(4),
    );
    assert_eq!(spans.len(), 1, "{spans:?}");
    let frames = nle_core::secs_f64(&(spans[0].end - spans[0].start))
        * nle_core::secs_f64(&project.fps.expect("fps"));
    assert!(
        (frames - frames.round()).abs() < 1e-9,
        "span is not frame-aligned: {frames}"
    );
    assert_eq!(spans[0].end, Seconds::from_integer(5), "{spans:?}");
}

#[test]
fn an_interior_snap_gap_is_closed() {
    let mut project = fixture();
    project.media[1].probe.format.duration = Some("5.02".into());
    let spans = crate::plan::plan_judged_angles(
        &project,
        &candidate(),
        &judge(&[(2.0, 5.02, 2), (5.02, 14.0, 1)], None),
        Seconds::from_integer(4),
    );
    assert_eq!(spans.len(), 2, "{spans:?}");
    assert_eq!(spans[0].end, spans[1].start, "{spans:?}");
    let covered = nle_core::secs_f64(&(spans[1].end - spans[0].start));
    assert!(
        (covered - nle_core::secs_f64(&(candidate().end - candidate().start))).abs() < 1e-9,
        "{spans:?}"
    );
}

#[test]
fn an_off_grid_candidate_start_stays_on_the_frame_grid() {
    let project = fixture();
    let mut off_grid = candidate();
    off_grid.start = Seconds::new(202, 100);
    let spans = crate::plan::plan_judged_angles(
        &project,
        &off_grid,
        &judge(&[(2.02, 14.0, 1)], None),
        Seconds::from_integer(4),
    );
    assert!(!spans.is_empty(), "{spans:?}");
    let fps = nle_core::secs_f64(&project.fps.expect("fps"));
    for span in spans {
        let frames = nle_core::secs_f64(&span.start) * fps;
        assert!(
            (frames - frames.round()).abs() < 1e-9,
            "span start is not frame-aligned: {frames}"
        );
    }
}

fn long_candidate() -> Candidate {
    let mut candidate = candidate();
    candidate.end = Seconds::from_integer(20);
    candidate.words = (0..20)
        .map(|second| nle_core::Word {
            text: format!("w{second}"),
            start: Seconds::from_integer(second),
            end: Seconds::new(second * 10 + 5, 10),
        })
        .collect();
    candidate
}

fn cams() -> std::collections::BTreeMap<u32, crate::visual::CamScore> {
    std::collections::BTreeMap::from([
        (
            1,
            crate::visual::CamScore {
                score: 0.4,
                sharp: 300.0,
                luma: 100.0,
                frames_with_face: 0,
                frames: 10,
                motion: 1.0,
            },
        ),
        (
            2,
            crate::visual::CamScore {
                score: 0.8,
                sharp: 300.0,
                luma: 100.0,
                frames_with_face: 0,
                frames: 10,
                motion: 1.0,
            },
        ),
        (
            3,
            crate::visual::CamScore {
                score: 0.6,
                sharp: 300.0,
                luma: 100.0,
                frames_with_face: 0,
                frames: 10,
                motion: 1.0,
            },
        ),
    ])
}

#[test]
fn variety_breaks_a_long_hold_on_a_usable_alternate() {
    let spans = crate::plan::plan_judged_angles_with(
        &fixture(),
        &long_candidate(),
        &judge(&[(2.0, 20.0, 1)], None),
        &cams(),
        [2, 3],
    );
    assert!(spans.len() > 1, "{spans:?}");
    assert!(
        spans.iter().any(|span| span.asset == 2),
        "no cutaway: {spans:?}"
    );
}

#[test]
fn variety_skips_a_short_hold_and_unusable_alternates() {
    let short = crate::plan::plan_judged_angles(
        &fixture(),
        &candidate(),
        &judge(&[(2.0, 14.0, 1)], None),
        Seconds::from_integer(4),
    );
    assert_eq!(short.len(), 1, "{short:?}");
    let unusable = std::collections::BTreeMap::from([(
        2,
        crate::visual::CamScore {
            score: 0.8,
            sharp: 0.0,
            luma: 0.0,
            frames_with_face: 0,
            frames: 10,
            motion: 0.0,
        },
    )]);
    let spans = crate::plan::plan_judged_angles_with(
        &fixture(),
        &long_candidate(),
        &judge(&[(2.0, 20.0, 1)], None),
        &unusable,
        [2, 3],
    );
    assert_eq!(spans.len(), 1, "{spans:?}");
}

fn words_until(end: i64) -> Vec<nle_core::Word> {
    (0..end)
        .map(|second| nle_core::Word {
            text: format!("w{second}"),
            start: Seconds::from_integer(second),
            end: Seconds::new(second * 10 + 5, 10),
        })
        .collect()
}

fn three_cam_fixture() -> Project {
    let mut project = fixture();
    project.media.push(asset(3, "cam_c.mp4", 60));
    project
        .groups
        .push(MediaGroup::new(3, "CAM 3", vec![part(3, 0, 0, 60)]));
    project
}

fn long_span_candidate(end: i64) -> Candidate {
    let mut candidate = candidate();
    candidate.end = Seconds::from_integer(end);
    candidate.words = words_until(end);
    candidate
}

#[test]
fn variety_treats_adjacent_same_camera_spans_as_one_hold() {
    let spans = crate::plan::plan_judged_angles_with(
        &fixture(),
        &long_candidate(),
        &judge(&[(2.0, 11.0, 1), (11.0, 20.0, 1)], None),
        &cams(),
        [2, 3],
    );
    assert!(spans.len() > 1, "{spans:?}");
    assert!(spans.iter().any(|span| span.asset == 2), "{spans:?}");
}

#[test]
fn no_per_cam_keeps_the_judge_spans_whole() {
    let spans = crate::plan::plan_judged_angles(
        &fixture(),
        &long_candidate(),
        &judge(&[(2.0, 20.0, 1)], None),
        Seconds::from_integer(20),
    );
    assert_eq!(spans.len(), 1, "{spans:?}");
}

#[test]
fn variety_alternates_across_two_cameras() {
    let spans = crate::plan::plan_judged_angles_with(
        &three_cam_fixture(),
        &long_span_candidate(47),
        &judge(&[(2.0, 47.0, 1)], None),
        &cams(),
        [2, 3],
    );
    let cuts: Vec<u32> = spans
        .iter()
        .filter(|span| span.asset != 1)
        .map(|span| span.asset)
        .collect();
    assert_eq!(cuts, vec![2, 3, 2], "{spans:?}");
}

#[test]
fn variety_skips_unscored_cameras() {
    let mut per_cam = cams();
    per_cam.remove(&3);
    let spans = crate::plan::plan_judged_angles_with(
        &three_cam_fixture(),
        &long_span_candidate(47),
        &judge(&[(2.0, 47.0, 1)], None),
        &per_cam,
        [2, 3],
    );
    assert!(!spans.iter().any(|span| span.asset == 3), "{spans:?}");
}

#[test]
fn an_appended_session_resolves_its_own_camera_parts() {
    let mut project = Project::new();
    project.active_sequence_mut().fps = Some(Seconds::from_integer(30));
    for (id, name) in [(1, "a"), (2, "b"), (3, "c"), (4, "d")] {
        project.media.push(asset(id, name, 60));
    }
    project
        .groups
        .push(MediaGroup::new(1, "CAM 1", vec![part(1, 0, 0, 20)]));
    project
        .groups
        .push(MediaGroup::new(2, "CAM 2", vec![part(2, 0, 0, 20)]));
    project
        .groups
        .push(MediaGroup::new(3, "CAM 1", vec![part(3, 20, 0, 60)]));
    project
        .groups
        .push(MediaGroup::new(4, "CAM 2", vec![part(4, 20, 0, 60)]));
    let candidate = Candidate {
        source: crate::candidate::CandidateSource::Selection,
        asset: 3,
        asset_name: "c".into(),
        start: Seconds::from_integer(22),
        end: Seconds::from_integer(28),
        moments: Vec::new(),
        words: Vec::new(),
        score: 1,
        rationale: "test".into(),
    };
    let spans = crate::plan::plan_judged_angles(
        &project,
        &candidate,
        &judge(&[(22.0, 28.0, 2)], None),
        Seconds::from_integer(4),
    );
    assert_eq!(spans.len(), 1, "{spans:?}");
    assert_eq!(spans[0].asset, 4, "{spans:?}");
}

#[test]
fn a_judge_fixture_with_no_usable_spans_falls_back() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("judge.json");
    std::fs::write(&path, r#"{"spans":[{"start":2,"end":6,"cam":99}]}"#).expect("judge");
    let options = crate::candidate::SelectOptions {
        angles: true,
        angle_fixture: Some(path),
        ..crate::candidate::SelectOptions::default()
    };
    let planned = crate::plan::planned_angles(&fixture(), &candidate(), &options).expect("plan");
    let fallback = plan_angles(&fixture(), &candidate(), options.angle_hold);
    assert_eq!(planned, fallback);
}

#[test]
fn a_partial_camera_still_serves_its_judged_span() {
    let mut project = fixture();
    project.groups[1].parts[0] = part(2, 0, 0, 6);
    let spans = crate::plan::plan_judged_angles(
        &project,
        &candidate(),
        &judge(&[(2.0, 6.0, 2), (6.0, 14.0, 1)], None),
        Seconds::from_integer(4),
    );
    assert_eq!(spans.len(), 2, "{spans:?}");
    assert_eq!(spans[0].asset, 2, "{spans:?}");
    assert_eq!(spans[0].end, Seconds::from_integer(6), "{spans:?}");
    assert_eq!(spans[1].asset, 1, "{spans:?}");
}

#[test]
fn variety_prefers_non_work_cameras_when_leaving_a_work_shot() {
    let spans = crate::plan::plan_judged_angles_with(
        &three_cam_fixture(),
        &long_span_candidate(47),
        &judge(&[(2.0, 47.0, 3)], None),
        &cams(),
        [2, 3],
    );
    let assets: Vec<u32> = spans.iter().map(|span| span.asset).collect();
    assert_eq!(assets, vec![3, 1, 3, 2, 3, 1, 3], "{spans:?}");
}

#[test]
fn variety_skips_a_camera_that_does_not_cover_the_candidate() {
    let mut project = three_cam_fixture();
    project.groups[2].parts[0] = part(3, 0, 0, 6);
    let spans = crate::plan::plan_judged_angles_with(
        &project,
        &long_span_candidate(47),
        &judge(&[(2.0, 47.0, 1)], None),
        &cams(),
        [2, 3],
    );
    assert!(
        !spans.iter().any(|span| span.asset == 3),
        "a 6s camera must not become a cutaway: {spans:?}"
    );
}

#[test]
fn a_long_overhead_hold_splits_at_word_pauses() {
    let cams = BTreeMap::from([(1, 1), (2, 4), (3, 6)]);
    let words = vec![
        Word {
            text: "fold".into(),
            start: Seconds::new(139, 10),
            end: Seconds::new(141, 10),
        },
        Word {
            text: "stack".into(),
            start: Seconds::new(199, 10),
            end: Seconds::new(201, 10),
        },
    ];
    let spans = split_long_overhead(
        vec![(Seconds::from_integer(10), Seconds::from_integer(26), 4)],
        true,
        &cams,
        [2, 3],
        &words,
    );
    assert_eq!(spans.len(), 3, "{spans:?}");
    assert_eq!(spans[0].2, 6, "close-up first");
    assert_eq!(spans[1].2, 4, "overhead in the middle");
    assert_eq!(spans[2].2, 6, "close-up last");
}

#[test]
fn material_view_keeps_the_judge_cuts_but_picks_the_larger_work_region() {
    let cams = BTreeMap::from([(1, 1), (2, 4), (3, 6)]);
    let frame = |cam: u32, t: f64, frac: f64| crate::frames::Frame {
        cam: Some(cam),
        t: Some(t),
        material: Some(crate::frames::Point {
            x: Some(0.5),
            y: Some(0.5),
            frac: Some(frac),
        }),
        ..crate::frames::Frame::default()
    };
    let mut frames = FrameSet::new();
    // The judge chose the close-up (asset 6); the overhead (asset 4)
    // frames more material in this span, so the work view should flip.
    frames.insert(2, vec![frame(2, 1.0, 0.08), frame(2, 2.0, 0.08)]);
    frames.insert(3, vec![frame(3, 1.0, 0.03), frame(3, 2.0, 0.03)]);
    let spans = material_view_spans(
        vec![
            (Seconds::from_integer(0), Seconds::from_integer(4), 6),
            // A speaker/wide span (asset 1) is never re-picked.
            (Seconds::from_integer(4), Seconds::from_integer(6), 1),
        ],
        &frames,
        &cams,
        [2, 3],
    );
    assert_eq!(spans[0].2, 4, "the view with more material wins");
    assert_eq!(spans[1].2, 1, "wide shots keep the judge's camera");
}

#[test]
fn a_disabled_split_keeps_the_overhead_hold() {
    let cams = BTreeMap::from([(1, 1), (2, 4), (3, 6)]);
    let words = vec![
        Word {
            text: "fold".into(),
            start: Seconds::new(139, 10),
            end: Seconds::new(141, 10),
        },
        Word {
            text: "stack".into(),
            start: Seconds::new(199, 10),
            end: Seconds::new(201, 10),
        },
    ];
    let spans = split_long_overhead(
        vec![(Seconds::from_integer(10), Seconds::from_integer(26), 4)],
        false,
        &cams,
        [2, 3],
        &words,
    );
    assert_eq!(spans.len(), 1, "{spans:?}");
    assert_eq!(spans[0].2, 4, "the overhead hold survives");
}

#[test]
fn the_medoid_ignores_a_single_outlier() {
    let span = |asset: u32, start: i64, end: i64| AngleSpan {
        asset,
        asset_name: format!("cam{asset}.mp4"),
        start: Seconds::from_integer(start),
        end: Seconds::from_integer(end),
    };
    let consensus = vec![span(2, 0, 10), span(3, 10, 20)];
    let outlier = vec![span(1, 0, 20)];
    let variants = vec![consensus.clone(), consensus, outlier];
    // The two consensus samples tie; either is a valid medoid.
    assert!(matches!(medoid_index(&variants), 0 | 1));
}
