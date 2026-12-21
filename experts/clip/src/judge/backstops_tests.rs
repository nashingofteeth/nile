use super::*;
use crate::frames::{Face, Frame, Point};

fn span(start: i64, end: i64, asset: u32) -> (Seconds, Seconds, u32) {
    (
        Seconds::from_integer(start),
        Seconds::from_integer(end),
        asset,
    )
}

fn cams() -> BTreeMap<u32, u32> {
    BTreeMap::from([(1, 1), (2, 2), (3, 3)])
}

fn per_cam() -> PerCam {
    BTreeMap::from([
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

fn frame(cam: u32, t: f64) -> Frame {
    Frame {
        cam: Some(cam),
        t: Some(t),
        ..Frame::default()
    }
}

#[test]
fn off_camera_gaze_reangles_to_a_work_camera() {
    let mut frames = FrameSet::new();
    frames.insert(
        1,
        (2..10)
            .map(|t| {
                let mut row = frame(1, t as f64);
                row.faces.push(Face {
                    yaw: Some(0.3),
                    ..Face::default()
                });
                row
            })
            .collect(),
    );
    let spans = gaze_avoid(
        vec![span(2, 10, 1)],
        &frames,
        &cams(),
        &per_cam(),
        1,
        [2, 3],
    );
    assert_eq!(spans, vec![span(2, 10, 2)]);
}

#[test]
fn centered_gaze_keeps_the_face_span() {
    let mut frames = FrameSet::new();
    frames.insert(
        1,
        (2..10)
            .map(|t| {
                let mut row = frame(1, t as f64);
                row.faces.push(Face {
                    yaw: Some(0.05),
                    ..Face::default()
                });
                row
            })
            .collect(),
    );
    let spans = gaze_avoid(
        vec![span(2, 10, 1)],
        &frames,
        &cams(),
        &per_cam(),
        1,
        [2, 3],
    );
    assert_eq!(spans, vec![span(2, 10, 1)]);
}

#[test]
fn gaze_prefers_a_work_camera_over_a_higher_scored_non_work_camera() {
    let mut frames = FrameSet::new();
    frames.insert(
        1,
        (2..10)
            .map(|t| {
                let mut row = frame(1, t as f64);
                row.faces.push(Face {
                    yaw: Some(0.3),
                    ..Face::default()
                });
                row
            })
            .collect(),
    );
    let cams = BTreeMap::from([(1, 1), (2, 2), (3, 3), (4, 4)]);
    let cam = |score| crate::visual::CamScore {
        score,
        sharp: 300.0,
        luma: 100.0,
        frames_with_face: 0,
        frames: 10,
        motion: 1.0,
    };
    let per_cam = BTreeMap::from([(2, cam(0.5)), (3, cam(0.4)), (4, cam(0.9))]);
    let spans = gaze_avoid(vec![span(2, 10, 1)], &frames, &cams, &per_cam, 1, [2, 3]);
    assert_eq!(spans, vec![span(2, 10, 2)]);
}

fn luma_rows(cam: u32, values: &[[f64; 3]]) -> Vec<Frame> {
    values
        .iter()
        .enumerate()
        .map(|(index, luma3)| {
            let mut row = frame(cam, index as f64 + 2.0);
            row.luma3 = Some(*luma3);
            row
        })
        .collect()
}

#[test]
fn a_pumping_crop_window_reangles_to_a_steadier_camera() {
    let mut frames = FrameSet::new();
    let pumping = [40.0, 80.0];
    frames.insert(
        2,
        luma_rows(
            2,
            &(0..8)
                .map(|index| [pumping[index % 2], pumping[index % 2], pumping[index % 2]])
                .collect::<Vec<_>>(),
        ),
    );
    frames.insert(3, luma_rows(3, &[[60.0, 60.0, 60.0]; 8]));
    let spans = brightness_avoid(vec![span(2, 10, 2)], &frames, &cams(), &per_cam());
    assert_eq!(spans, vec![span(2, 10, 3)]);
}

#[test]
fn a_steady_crop_window_keeps_its_camera() {
    let mut frames = FrameSet::new();
    frames.insert(2, luma_rows(2, &[[60.0, 60.0, 60.0]; 8]));
    frames.insert(3, luma_rows(3, &[[50.0, 50.0, 50.0]; 8]));
    let spans = brightness_avoid(vec![span(2, 10, 2)], &frames, &cams(), &per_cam());
    assert_eq!(spans, vec![span(2, 10, 2)]);
}

#[test]
fn the_crop_window_follows_vivid_x_when_weighting_thirds() {
    let mut frames = FrameSet::new();
    let mut rows = luma_rows(
        2,
        &(0..8)
            .map(|index| {
                let centre = if index % 2 == 0 { 20.0 } else { 100.0 };
                [60.0, centre, 60.0]
            })
            .collect::<Vec<_>>(),
    );
    for row in &mut rows {
        row.vivid = Some(Point {
            x: Some(0.1),
            y: None,
            frac: None,
        });
    }
    frames.insert(2, rows);
    frames.insert(3, luma_rows(3, &[[60.0, 60.0, 60.0]; 8]));
    let spans = brightness_avoid(vec![span(2, 10, 2)], &frames, &cams(), &per_cam());
    assert_eq!(spans, vec![span(2, 10, 2)]);
}

#[test]
fn too_few_luma_samples_leave_the_span_alone() {
    let mut frames = FrameSet::new();
    frames.insert(2, luma_rows(2, &[[40.0, 40.0, 40.0], [90.0, 90.0, 90.0]]));
    frames.insert(3, luma_rows(3, &[[60.0, 60.0, 60.0]; 8]));
    let spans = brightness_avoid(vec![span(2, 10, 2)], &frames, &cams(), &per_cam());
    assert_eq!(spans, vec![span(2, 10, 2)]);
}

#[test]
fn work_spans_without_samples_are_left_alone() {
    let mut frames = FrameSet::new();
    // cam 2 has a row, but none inside the span: missing data, not an
    // empty table, so the span is not re-angled to the material cam 3.
    frames.insert(2, vec![frame(2, 50.0)]);
    frames.insert(
        3,
        (2..10)
            .map(|t| {
                let mut row = frame(3, t as f64);
                row.material = Some(Point {
                    x: Some(0.5),
                    y: None,
                    frac: Some(0.01),
                });
                row
            })
            .collect(),
    );
    let spans = work_visibility(vec![span(2, 10, 2)], &frames, &cams(), 1, [2, 3]);
    assert_eq!(spans, vec![span(2, 10, 2)]);
}

#[test]
fn a_dead_camera_is_not_a_brightness_alternate() {
    let mut frames = FrameSet::new();
    frames.insert(1, luma_rows(1, &[[60.0, 60.0, 60.0]; 8]));
    let pumping = [40.0, 80.0];
    frames.insert(
        2,
        luma_rows(
            2,
            &(0..8)
                .map(|index| [pumping[index % 2]; 3])
                .collect::<Vec<_>>(),
        ),
    );
    frames.insert(3, luma_rows(3, &[[60.0, 60.0, 60.0]; 8]));
    let mut per_cam = per_cam();
    per_cam.get_mut(&1).expect("cam 1").luma = 10.0;
    let spans = brightness_avoid(vec![span(2, 10, 2)], &frames, &cams(), &per_cam);
    assert_eq!(spans, vec![span(2, 10, 3)]);
}

#[test]
fn brightness_does_not_shield_a_work_span_from_visibility() {
    let mut frames = FrameSet::new();
    frames.insert(1, luma_rows(1, &[[60.0, 60.0, 60.0]; 8]));
    let pumping = [40.0, 80.0];
    let rows = |cam| {
        luma_rows(
            cam,
            &(0..8)
                .map(|index| [pumping[index % 2]; 3])
                .collect::<Vec<_>>(),
        )
    };
    frames.insert(2, rows(2));
    let mut cam3 = rows(3);
    for row in &mut cam3 {
        row.material = Some(Point {
            x: Some(0.5),
            y: None,
            frac: Some(0.01),
        });
    }
    frames.insert(3, cam3);
    let spans = apply_backstops(
        vec![span(2, 10, 2)],
        &frames,
        &cams(),
        &per_cam(),
        1,
        [2, 3],
        &[],
    );
    assert_eq!(spans, vec![span(2, 10, 3)]);
}

#[test]
fn short_work_spans_are_not_reangled() {
    let mut frames = FrameSet::new();
    frames.insert(2, (2..3).map(|t| frame(2, t as f64)).collect());
    frames.insert(
        3,
        (2..3)
            .map(|t| {
                let mut row = frame(3, t as f64);
                row.material = Some(Point {
                    x: Some(0.5),
                    y: None,
                    frac: Some(0.01),
                });
                row
            })
            .collect(),
    );
    let spans = work_visibility(vec![span(2, 3, 2)], &frames, &cams(), 1, [2, 3]);
    assert_eq!(spans, vec![span(2, 3, 2)]);
}

#[test]
fn a_work_fallback_to_face_is_not_undone_by_gaze() {
    let mut frames = FrameSet::new();
    frames.insert(
        1,
        (2..10)
            .map(|t| {
                let mut row = frame(1, t as f64);
                row.faces.push(Face {
                    yaw: Some(0.3),
                    ..Face::default()
                });
                row
            })
            .collect(),
    );
    frames.insert(2, (2..10).map(|t| frame(2, t as f64)).collect());
    let spans = apply_backstops(
        vec![span(2, 10, 2)],
        &frames,
        &cams(),
        &per_cam(),
        1,
        [2, 3],
        &[],
    );
    assert_eq!(spans, vec![span(2, 10, 1)]);
}

#[test]
fn empty_work_frames_reangle_within_the_work_cameras() {
    let mut frames = FrameSet::new();
    frames.insert(2, (2..10).map(|t| frame(2, t as f64)).collect());
    frames.insert(
        3,
        (2..10)
            .map(|t| {
                let mut row = frame(3, t as f64);
                row.material = Some(Point {
                    x: Some(0.5),
                    y: None,
                    frac: Some(0.01),
                });
                row
            })
            .collect(),
    );
    let spans = work_visibility(vec![span(2, 10, 2)], &frames, &cams(), 1, [2, 3]);
    assert_eq!(spans, vec![span(2, 10, 3)]);
}

#[test]
fn a_hands_cutaway_waits_for_the_work_to_arrive() {
    let mut frames = FrameSet::new();
    let mut rows: Vec<Frame> = (2..4).map(|t| frame(2, t as f64)).collect();
    let mut visible = frame(2, 4.0);
    visible.vivid = Some(Point {
        x: Some(0.5),
        y: None,
        frac: Some(0.01),
    });
    rows.push(visible);
    rows.extend((5..10).map(|t| frame(2, t as f64)));
    frames.insert(2, rows);
    let spans = cut_in_gate(
        vec![span(0, 2, 1), span(2, 10, 2)],
        &frames,
        &cams(),
        [2, 3],
    );
    assert_eq!(spans, vec![span(0, 4, 1), span(4, 10, 2)]);
}

#[test]
fn no_frames_leave_the_plan_alone() {
    let spans = vec![span(2, 10, 2)];
    let out = apply_backstops(
        spans.clone(),
        &FrameSet::new(),
        &cams(),
        &per_cam(),
        1,
        [2, 3],
        &[],
    );
    assert_eq!(out, spans);
}
use nle_core::{Asset, MediaGroup, MediaPart, Project};

fn asset(id: u32, name: &str) -> Asset {
    Asset {
        id,
        path: name.into(),
        probe: nle_core::testing::Probe::new().duration("60").build(),
    }
}

fn part(asset: u32) -> MediaPart {
    MediaPart {
        asset,
        group_start: Seconds::from_integer(0),
        file_start: Seconds::from_integer(0),
        duration: Seconds::from_integer(60),
    }
}

fn three_cam_fixture() -> Project {
    let mut project = Project::new();
    project.active_sequence_mut().fps = Some(Seconds::from_integer(30));
    for (id, name) in [(1, "a"), (2, "b"), (3, "c")] {
        project.media.push(asset(id, name));
    }
    for cam in 1..=3 {
        project
            .groups
            .push(MediaGroup::new(cam, format!("CAM {cam}"), vec![part(cam)]));
    }
    project
}

fn candidate() -> crate::candidate::Candidate {
    crate::candidate::Candidate {
        source: crate::candidate::CandidateSource::Selection,
        asset: 1,
        asset_name: "a".into(),
        start: Seconds::from_integer(2),
        end: Seconds::from_integer(14),
        moments: Vec::new(),
        words: Vec::new(),
        score: 1,
        rationale: "test".into(),
    }
}

#[test]
fn planned_angles_feeds_frames_into_the_backstops() {
    let dir = tempfile::tempdir().expect("temp dir");
    let judge_path = dir.path().join("judge.json");
    std::fs::write(&judge_path, r#"{"spans":[{"start":2,"end":14,"cam":2}]}"#).expect("judge");
    let per_cam_path = dir.path().join("per-cam.json");
    std::fs::write(
        &per_cam_path,
        r#"{"per_cam":{
              "2":{"score":0.5,"sharp":300,"luma":100,"frames_with_face":0,"frames":10,"motion":1},
              "3":{"score":0.4,"sharp":300,"luma":100,"frames_with_face":0,"frames":10,"motion":1}
            }}"#,
    )
    .expect("per-cam");
    let frames_path = dir.path().join("frames.json");
    let mut rows = Vec::new();
    for second in 2..14 {
        rows.push(serde_json::json!({"cam":2,"t":second,"material":null}));
        rows.push(serde_json::json!({
            "cam":3,
            "t":second,
            "material":{"x":0.5,"frac":0.01}
        }));
    }
    std::fs::write(
        &frames_path,
        serde_json::json!({"frames": rows}).to_string(),
    )
    .expect("frames");
    let options = crate::candidate::SelectOptions {
        angles: true,
        angle_fixture: Some(judge_path),
        per_cam: Some(per_cam_path),
        frames: Some(frames_path),
        work_cams: [2, 3],
        ..crate::candidate::SelectOptions::default()
    };
    let spans =
        crate::plan::planned_angles(&three_cam_fixture(), &candidate(), &options).expect("plan");
    assert!(
        spans.iter().any(|span| span.asset == 3),
        "the empty work span should re-angle to CAM3: {spans:?}"
    );
}

fn mouth_frame(cam: u32, t: f64, motion: Option<f64>, mar: Option<f64>) -> Frame {
    let mut row = frame(cam, t);
    row.faces.push(Face {
        mouth_motion: motion,
        mar,
        ..Face::default()
    });
    row
}

fn visible_work(t: f64) -> Frame {
    let mut row = frame(2, t);
    row.material = Some(Point {
        x: Some(0.5),
        y: None,
        frac: Some(0.05),
    });
    row
}

#[test]
fn a_silent_face_span_reangles_to_visible_work() {
    let mut frames = FrameSet::new();
    frames.insert(
        1,
        (2..10)
            .map(|t| mouth_frame(1, t as f64, Some(0.2), None))
            .collect(),
    );
    frames.insert(2, (2..10).map(|t| visible_work(t as f64)).collect());
    let spans = speaker_activity(vec![span(2, 10, 1)], &frames, &cams(), 1, [2, 3], &[]);
    assert_eq!(spans, vec![span(2, 10, 2)]);
}

#[test]
fn an_active_face_span_stays_on_the_speaker() {
    let mut frames = FrameSet::new();
    frames.insert(
        1,
        (2..10)
            .map(|t| mouth_frame(1, t as f64, Some(8.0), None))
            .collect(),
    );
    frames.insert(2, (2..10).map(|t| visible_work(t as f64)).collect());
    let spans = speaker_activity(vec![span(2, 10, 1)], &frames, &cams(), 1, [2, 3], &[]);
    assert_eq!(spans, vec![span(2, 10, 1)]);
}

#[test]
fn missing_face_activity_data_leaves_the_span_alone() {
    let mut frames = FrameSet::new();
    frames.insert(1, (2..10).map(|t| frame(1, t as f64)).collect());
    frames.insert(2, (2..10).map(|t| visible_work(t as f64)).collect());
    let spans = speaker_activity(vec![span(2, 10, 1)], &frames, &cams(), 1, [2, 3], &[]);
    assert_eq!(spans, vec![span(2, 10, 1)]);
}

#[test]
fn a_silent_face_span_does_not_cut_to_empty_work() {
    let mut frames = FrameSet::new();
    frames.insert(
        1,
        (2..10)
            .map(|t| mouth_frame(1, t as f64, Some(0.1), None))
            .collect(),
    );
    frames.insert(2, (2..10).map(|t| frame(2, t as f64)).collect());
    let spans = speaker_activity(vec![span(2, 10, 1)], &frames, &cams(), 1, [2, 3], &[]);
    assert_eq!(spans, vec![span(2, 10, 1)]);
}

#[test]
fn legacy_mar_falls_back_for_speaker_activity() {
    let mut frames = FrameSet::new();
    frames.insert(
        1,
        (2..10)
            .map(|t| mouth_frame(1, t as f64, None, Some(0.01)))
            .collect(),
    );
    frames.insert(2, (2..10).map(|t| visible_work(t as f64)).collect());
    let silent = speaker_activity(vec![span(2, 10, 1)], &frames, &cams(), 1, [2, 3], &[]);
    assert_eq!(silent, vec![span(2, 10, 2)]);

    frames.insert(
        1,
        (2..10)
            .map(|t| mouth_frame(1, t as f64, None, Some(0.12)))
            .collect(),
    );
    let active = speaker_activity(vec![span(2, 10, 1)], &frames, &cams(), 1, [2, 3], &[]);
    assert_eq!(active, vec![span(2, 10, 1)]);
}

#[test]
fn a_speech_turn_keeps_a_face_span_active() {
    let mut frames = FrameSet::new();
    frames.insert(
        1,
        (2..10)
            .map(|t| mouth_frame(1, t as f64, Some(0.1), Some(0.01)))
            .collect(),
    );
    frames.insert(2, (2..10).map(|t| visible_work(t as f64)).collect());
    let speech = [(Seconds::from_integer(2), Seconds::from_integer(10))];
    let spans = speaker_activity(vec![span(2, 10, 1)], &frames, &cams(), 1, [2, 3], &speech);
    assert_eq!(spans, vec![span(2, 10, 1)]);
}

#[test]
fn a_face_span_outside_speech_turns_reangles_to_visible_work() {
    let mut frames = FrameSet::new();
    frames.insert(
        1,
        (2..10)
            .map(|t| mouth_frame(1, t as f64, Some(14.0), None))
            .collect(),
    );
    frames.insert(2, (2..10).map(|t| visible_work(t as f64)).collect());
    let speech = [(Seconds::from_integer(0), Seconds::from_integer(1))];
    let spans = speaker_activity(vec![span(2, 10, 1)], &frames, &cams(), 1, [2, 3], &speech);
    assert_eq!(spans, vec![span(2, 10, 2)]);
}

#[test]
fn a_listener_looking_off_camera_does_not_reangle_the_speaker() {
    let mut frames = FrameSet::new();
    frames.insert(
        1,
        (2..10)
            .map(|t| {
                let mut row = frame(1, t as f64);
                row.faces.push(Face {
                    x: Some(0.3),
                    yaw: Some(0.04),
                    ..Face::default()
                });
                row.faces.push(Face {
                    x: Some(0.7),
                    yaw: Some(0.3),
                    ..Face::default()
                });
                row
            })
            .collect(),
    );
    let spans = gaze_avoid(
        vec![span(2, 10, 1)],
        &frames,
        &cams(),
        &per_cam(),
        1,
        [2, 3],
    );
    assert_eq!(
        spans,
        vec![span(2, 10, 1)],
        "one centered face keeps the shot; the listener's gaze is not the subject"
    );
}

#[test]
fn a_silent_tail_moves_to_work_while_speech_keeps_the_face_camera() {
    let mut frames = FrameSet::new();
    frames.insert(
        1,
        (0..12)
            .map(|t| mouth_frame(1, t as f64, Some(14.0), None))
            .collect(),
    );
    frames.insert(2, (0..12).map(|t| visible_work(t as f64)).collect());
    let speech = [(Seconds::from_integer(0), Seconds::from_integer(2))];
    let spans = speaker_activity(vec![span(0, 6, 1)], &frames, &cams(), 1, [2, 3], &speech);
    assert_eq!(
        spans,
        vec![span(0, 2, 1), span(2, 6, 2)],
        "only the speech part stays on the face camera: {spans:?}"
    );
}

#[test]
fn a_mid_speech_span_splits_silent_head_and_tail() {
    let mut frames = FrameSet::new();
    frames.insert(
        1,
        (0..12)
            .map(|t| mouth_frame(1, t as f64, Some(14.0), None))
            .collect(),
    );
    frames.insert(2, (0..12).map(|t| visible_work(t as f64)).collect());
    let speech = [(Seconds::from_integer(3), Seconds::from_integer(5))];
    let spans = speaker_activity(vec![span(0, 8, 1)], &frames, &cams(), 1, [2, 3], &speech);
    assert_eq!(
        spans,
        vec![span(0, 3, 2), span(3, 5, 1), span(5, 8, 2)],
        "silent head and tail move to visible work: {spans:?}"
    );
}

#[test]
fn a_short_silent_gap_does_not_flicker_the_face_camera() {
    let mut frames = FrameSet::new();
    frames.insert(
        1,
        (0..12)
            .map(|t| mouth_frame(1, t as f64, Some(14.0), None))
            .collect(),
    );
    frames.insert(2, (0..12).map(|t| visible_work(t as f64)).collect());
    let speech = [
        (Seconds::from_integer(0), Seconds::from_integer(4)),
        (Seconds::new(24, 5), Seconds::from_integer(8)),
    ];
    let spans = speaker_activity(vec![span(0, 8, 1)], &frames, &cams(), 1, [2, 3], &speech);
    assert_eq!(
        spans,
        vec![span(0, 8, 1)],
        "a 0.8 s gap stays on the face camera: {spans:?}"
    );
}

#[test]
fn a_tiny_speech_fragment_does_not_create_a_face_flash() {
    let mut frames = FrameSet::new();
    frames.insert(
        1,
        (0..12)
            .map(|t| mouth_frame(1, t as f64, Some(14.0), None))
            .collect(),
    );
    frames.insert(2, (0..12).map(|t| visible_work(t as f64)).collect());
    let speech = [
        (Seconds::from_integer(0), Seconds::from_integer(2)),
        (Seconds::new(39, 5), Seconds::from_integer(8)),
    ];
    let spans = speaker_activity(vec![span(0, 8, 1)], &frames, &cams(), 1, [2, 3], &speech);
    assert_eq!(
        spans,
        vec![span(0, 2, 1), span(2, 8, 2)],
        "a 0.2 s speech fragment stays on work: {spans:?}"
    );
}

#[test]
fn a_silent_tail_stays_when_no_work_camera_is_visible() {
    let mut frames = FrameSet::new();
    frames.insert(
        1,
        (0..12)
            .map(|t| mouth_frame(1, t as f64, Some(14.0), None))
            .collect(),
    );
    frames.insert(2, (0..12).map(|t| frame(2, t as f64)).collect());
    let speech = [(Seconds::from_integer(0), Seconds::from_integer(2))];
    let spans = speaker_activity(vec![span(0, 6, 1)], &frames, &cams(), 1, [2, 3], &speech);
    assert_eq!(
        spans,
        vec![span(0, 6, 1)],
        "no visible work view means keep the face span: {spans:?}"
    );
}

#[path = "backstops_framing_tests.rs"]
mod framing;
