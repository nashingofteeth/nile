//! Deterministic angle backstops over per-frame CV rows.
//!
//! Ports clipgen's work-visibility, gaze and cut-in gates. The planner calls
//! these on source-time spans before the final frame snap.

use std::collections::BTreeMap;

use nle_core::Seconds;

use crate::frames::{Frame, FrameSet};
use crate::variety::{cam_score, cam_usable};
use crate::visual::PerCam;

fn secs(value: f64) -> Seconds {
    Seconds::new((value * 1000.0).round() as i64, 1000)
}

fn at(frame: &Frame) -> Option<f64> {
    frame.t.filter(|value| value.is_finite())
}

fn median(values: Vec<f64>) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut values = values;
    values.sort_by(f64::total_cmp);
    Some(values[values.len() / 2])
}

fn cam_for_asset(cams: &BTreeMap<u32, u32>, asset: u32) -> Option<u32> {
    cams.iter()
        .find(|(_, value)| **value == asset)
        .map(|(cam, _)| *cam)
}

/// A work frame shows vivid work, a subject box, or material.
fn visible(frame: &Frame) -> bool {
    frame.vivid.as_ref().and_then(|point| point.x).is_some()
        || frame.subject.as_ref().and_then(|point| point.x).is_some()
        || frame
            .material
            .as_ref()
            .is_some_and(|point| point.x.is_some() && point.frac.unwrap_or(0.0) >= 0.0015)
}

fn work_quality(
    rows: &[Frame],
    start: f64,
    end: f64,
    sharp_ref: Option<f64>,
) -> (f64, f64, Option<f64>, bool) {
    let samples: Vec<&Frame> = rows
        .iter()
        .filter(|frame| at(frame).is_some_and(|t| t >= start - 0.3 && t <= end + 0.3))
        .collect();
    if samples.is_empty() {
        return (0.0, 0.0, None, false);
    }
    let material: Vec<f64> = samples
        .iter()
        .filter_map(|frame| frame.material.as_ref())
        .filter(|point| point.x.is_some() && point.frac.unwrap_or(0.0) >= 0.0015)
        .filter_map(|point| point.frac)
        .collect();
    let presence = material.len() as f64 / samples.len() as f64;
    let frac = median(material).unwrap_or(0.0);
    let sharp = median(
        samples
            .iter()
            .filter_map(|frame| frame.sharp)
            .filter(|value| value.is_finite())
            .collect(),
    );
    let blurry = sharp_ref.is_some_and(|reference| {
        reference > 0.0 && sharp.is_some_and(|value| value < reference * 0.45)
    });
    (
        presence,
        frac,
        sharp,
        presence >= 0.35 && frac >= 0.002 && !blurry,
    )
}

fn sharp_ref(rows: &[Frame]) -> Option<f64> {
    median(
        rows.iter()
            .filter_map(|frame| frame.sharp)
            .filter(|value| value.is_finite())
            .collect(),
    )
}

fn best_alternate(
    cams: &BTreeMap<u32, u32>,
    per_cam: &PerCam,
    exclude: u32,
    work_cams: [u32; 2],
) -> Option<u32> {
    work_cams
        .iter()
        .copied()
        .filter(|cam| *cam != exclude && cams.contains_key(cam) && cam_usable(per_cam, *cam))
        .max_by(|left, right| cam_score(per_cam, *left).total_cmp(&cam_score(per_cam, *right)))
}

/// Re-angle an unusable work span to a work camera that shows the action.
fn work_visibility(
    spans: Vec<(Seconds, Seconds, u32)>,
    frames: &FrameSet,
    cams: &BTreeMap<u32, u32>,
    face_cam: u32,
    work_cams: [u32; 2],
) -> Vec<(Seconds, Seconds, u32)> {
    let mut out = Vec::with_capacity(spans.len());
    for (start, end, asset) in spans {
        let Some(cam) = cam_for_asset(cams, asset) else {
            out.push((start, end, asset));
            continue;
        };
        if !work_cams.contains(&cam) || !frames.contains_key(&cam) {
            out.push((start, end, asset));
            continue;
        }
        let start_s = nle_core::secs_f64(&start);
        let end_s = nle_core::secs_f64(&end);
        if end_s - start_s < 1.2 {
            out.push((start, end, asset));
            continue;
        }
        let rows = frames.get(&cam).map(Vec::as_slice).unwrap_or(&[]);
        if work_quality(rows, start_s, end_s, sharp_ref(rows)).3 {
            out.push((start, end, asset));
            continue;
        }
        let alternate = work_cams
            .iter()
            .copied()
            .filter(|candidate| *candidate != cam)
            .filter_map(|candidate| {
                cams.get(&candidate)?;
                let rows = frames.get(&candidate)?;
                let (presence, frac, _, usable) =
                    work_quality(rows, start_s, end_s, sharp_ref(rows));
                usable.then_some((candidate, presence * frac))
            })
            .max_by(|left, right| left.1.total_cmp(&right.1))
            .map(|(candidate, _)| candidate)
            .or_else(|| cams.contains_key(&face_cam).then_some(face_cam));
        match alternate.and_then(|candidate| cams.get(&candidate).copied()) {
            Some(asset) => out.push((start, end, asset)),
            None => out.push((start, end, asset)),
        }
    }
    out
}

/// Re-angle a face hold where the speaker looks off-camera for most frames.
fn gaze_avoid(
    spans: Vec<(Seconds, Seconds, u32)>,
    frames: &FrameSet,
    cams: &BTreeMap<u32, u32>,
    per_cam: &PerCam,
    face_cam: u32,
    work_cams: [u32; 2],
) -> Vec<(Seconds, Seconds, u32)> {
    let mut out = Vec::with_capacity(spans.len());
    for (start, end, asset) in spans {
        let Some(cam) = cam_for_asset(cams, asset) else {
            out.push((start, end, asset));
            continue;
        };
        if cam != face_cam {
            out.push((start, end, asset));
            continue;
        }
        let start_s = nle_core::secs_f64(&start);
        let end_s = nle_core::secs_f64(&end);
        let rows: Vec<&Frame> = frames
            .get(&cam)
            .into_iter()
            .flatten()
            .filter(|frame| {
                at(frame).is_some_and(|t| t >= start_s - 0.5 && t <= end_s + 0.5)
                    && frame.faces.iter().any(|face| face.yaw.is_some())
            })
            .collect();
        if rows.len() < 3 {
            out.push((start, end, asset));
            continue;
        }
        let off = rows
            .iter()
            .filter(|frame| {
                frame
                    .faces
                    .iter()
                    .any(|face| face.yaw.is_some_and(|yaw| yaw.abs() > 0.12))
            })
            .count();
        if off as f64 / rows.len() as f64 <= 0.5 {
            out.push((start, end, asset));
            continue;
        }
        match best_alternate(cams, per_cam, face_cam, work_cams)
            .and_then(|cam| cams.get(&cam).copied())
        {
            Some(asset) => out.push((start, end, asset)),
            None => out.push((start, end, asset)),
        }
    }
    out
}

/// Do not open a work cutaway on an empty frame; shift to the work's arrival.
fn cut_in_gate(
    spans: Vec<(Seconds, Seconds, u32)>,
    frames: &FrameSet,
    cams: &BTreeMap<u32, u32>,
    work_cams: [u32; 2],
) -> Vec<(Seconds, Seconds, u32)> {
    let mut out: Vec<(Seconds, Seconds, u32)> = Vec::with_capacity(spans.len());
    for (start, end, asset) in spans {
        let Some(cam) = cam_for_asset(cams, asset) else {
            out.push((start, end, asset));
            continue;
        };
        if !work_cams.contains(&cam) {
            out.push((start, end, asset));
            continue;
        }
        let Some(rows) = frames.get(&cam) else {
            out.push((start, end, asset));
            continue;
        };
        let start_s = nle_core::secs_f64(&start);
        let end_s = nle_core::secs_f64(&end);
        let early = rows.iter().any(|frame| {
            at(frame).is_some_and(|t| t >= start_s - 0.05 && t <= start_s + 1.2) && visible(frame)
        });
        if early {
            out.push((start, end, asset));
            continue;
        }
        let first = rows.iter().find(|frame| {
            at(frame).is_some_and(|t| t >= start_s + 1.2 && t <= end_s.min(start_s + 2.5))
                && visible(frame)
        });
        let Some(first) = first.and_then(at) else {
            out.push((start, end, asset));
            continue;
        };
        if let Some(previous) = out.last_mut()
            && (nle_core::secs_f64(&previous.1) - start_s).abs() < 0.05
        {
            previous.1 = secs(first);
        }
        let start = secs(first);
        if start < end {
            out.push((start, end, asset));
        }
    }
    out
}

/// Run the per-frame backstops. Gaze runs before work visibility so a
/// work-to-face fallback is not undone; clipgen computes both from the
/// original judged spans and layers them later.
pub(crate) fn apply_backstops(
    spans: Vec<(Seconds, Seconds, u32)>,
    frames: &FrameSet,
    cams: &BTreeMap<u32, u32>,
    per_cam: &PerCam,
    face_cam: u32,
    work_cams: [u32; 2],
) -> Vec<(Seconds, Seconds, u32)> {
    if frames.is_empty() {
        return spans;
    }
    let spans = gaze_avoid(spans, frames, cams, per_cam, face_cam, work_cams);
    let spans = work_visibility(spans, frames, cams, face_cam, work_cams);
    cut_in_gate(spans, frames, cams, work_cams)
}

#[cfg(test)]
mod tests {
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
        );
        assert_eq!(out, spans);
    }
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
        let spans = crate::plan::planned_angles(&three_cam_fixture(), &candidate(), &options)
            .expect("plan");
        assert!(
            spans.iter().any(|span| span.asset == 3),
            "the empty work span should re-angle to CAM3: {spans:?}"
        );
    }
}
