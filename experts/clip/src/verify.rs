//! Framing verification over CV samples of the rendered clip.
//!
//! Ports clipgen's pure `scoreSamples`: a face row passes when a detected face
//! is fully inside the 9:16 window at a readable size (and its gaze is on
//! camera); a hands row passes when vivid work or the static subject box is
//! visible, and is unchecked when the detector cannot see either. Sampling the
//! rendered file and the crop-target/stability checks stay external inputs
//! (`--frames`), like the angle judge.

use serde::Serialize;

use crate::frames::{Frame, FrameSet};

/// One failed framing sample.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VerifyFailure {
    /// Rendered-clip seconds.
    pub t: f64,
    /// Camera number.
    pub cam: u32,
    /// Why it failed.
    pub why: &'static str,
}

/// The framing score.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct VerifyReport {
    /// Samples that made a claim (passed or failed).
    pub checked: usize,
    /// Samples that passed.
    pub passed: usize,
    /// Samples the detector could not judge.
    pub unchecked: usize,
    /// Per-sample failures.
    pub failures: Vec<VerifyFailure>,
    /// `passed / checked`, or `None` when nothing was checkable.
    pub score: Option<f64>,
}

fn visible(point: &Option<crate::frames::Point>) -> bool {
    point
        .as_ref()
        .and_then(|point| point.x)
        .is_some_and(f64::is_finite)
}

fn good_face(frame: &Frame) -> bool {
    frame.faces.iter().any(|face| {
        let (Some(x), Some(w)) = (face.x, face.w) else {
            return false;
        };
        if w < 0.08 {
            return false;
        }
        let left = x - w / 2.0;
        let right = x + w / 2.0;
        left >= 0.04 && right <= 0.96
    })
}

/// Score every frame of the per-camera sample set.
pub fn score_samples(frames: &FrameSet, hands: [u32; 2]) -> VerifyReport {
    let mut report = VerifyReport::default();
    for (cam, rows) in frames {
        for frame in rows {
            let t = frame.t.unwrap_or(0.0);
            let hands_cam = hands.contains(cam);
            if hands_cam {
                if visible(&frame.vivid) || visible(&frame.subject) {
                    report.checked += 1;
                    report.passed += 1;
                } else {
                    report.unchecked += 1;
                }
                continue;
            }
            let detected = frame
                .faces
                .iter()
                .any(|face| face.x.is_some_and(f64::is_finite));
            let good = good_face(frame);
            let work_visible = visible(&frame.vivid) || visible(&frame.subject);
            if !detected && work_visible {
                // The presenter holding the work in front of their face is not
                // a framing failure; the detector simply has no face.
                report.unchecked += 1;
                continue;
            }
            report.checked += 1;
            if good {
                report.passed += 1;
            } else {
                report.failures.push(VerifyFailure {
                    t: (t * 10.0).round() / 10.0,
                    cam: *cam,
                    why: "no speaker face centred in frame",
                });
            }
            if good
                && frame
                    .faces
                    .iter()
                    .any(|face| face.yaw.is_some_and(|yaw| yaw.abs() > 0.2))
            {
                report.failures.push(VerifyFailure {
                    t: (t * 10.0).round() / 10.0,
                    cam: *cam,
                    why: "speaker looking off-camera (gaze)",
                });
            }
        }
    }
    report.score = (report.checked > 0).then_some(report.passed as f64 / report.checked as f64);
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frames::{Face, Point};

    fn frame(cam: u32, t: f64) -> Frame {
        Frame {
            cam: Some(cam),
            t: Some(t),
            ..Frame::default()
        }
    }

    fn face(x: f64, w: f64, yaw: Option<f64>) -> Face {
        Face {
            x: Some(x),
            w: Some(w),
            yaw,
            ..Face::default()
        }
    }

    #[test]
    fn a_centred_face_passes_and_a_clipped_face_fails() {
        let mut frames = FrameSet::new();
        let mut good = frame(1, 1.0);
        good.faces.push(face(0.5, 0.2, Some(0.0)));
        let mut clipped = frame(1, 2.0);
        clipped.faces.push(face(0.04, 0.2, None));
        frames.insert(1, vec![good, clipped]);
        let report = score_samples(&frames, [2, 3]);
        assert_eq!(report.checked, 2);
        assert_eq!(report.passed, 1);
        assert_eq!(report.failures.len(), 1);
        assert_eq!(report.failures[0].why, "no speaker face centred in frame");
        assert_eq!(report.score, Some(0.5));
    }

    #[test]
    fn hands_pass_on_vivid_work_and_are_unchecked_without_it() {
        let mut frames = FrameSet::new();
        let mut work = frame(2, 1.0);
        work.vivid = Some(Point {
            x: Some(0.5),
            y: None,
            frac: Some(0.02),
        });
        let empty = frame(3, 2.0);
        frames.insert(2, vec![work]);
        frames.insert(3, vec![empty]);
        let report = score_samples(&frames, [2, 3]);
        assert_eq!(report.checked, 1);
        assert_eq!(report.passed, 1);
        assert_eq!(report.unchecked, 1);
        assert!(report.failures.is_empty());
    }

    #[test]
    fn a_face_behind_work_is_unchecked_not_a_failure() {
        let mut frames = FrameSet::new();
        let mut hidden = frame(1, 1.0);
        hidden.vivid = Some(Point {
            x: Some(0.5),
            y: None,
            frac: Some(0.1),
        });
        frames.insert(1, vec![hidden]);
        let report = score_samples(&frames, [2, 3]);
        assert_eq!(report.unchecked, 1);
        assert_eq!(report.checked, 0);
        assert!(report.failures.is_empty());
        assert_eq!(report.score, None);
    }

    #[test]
    fn a_tiny_face_and_a_right_edge_face_fail_but_the_inclusive_edge_passes() {
        let mut frames = FrameSet::new();
        let mut tiny = frame(1, 1.0);
        tiny.faces.push(face(0.5, 0.07, None));
        let mut edge = frame(1, 2.0);
        edge.faces.push(face(0.88, 0.16, None));
        let mut over = frame(1, 3.0);
        over.faces.push(face(0.9, 0.2, None));
        frames.insert(1, vec![tiny, edge, over]);
        let report = score_samples(&frames, [2, 3]);
        assert_eq!(report.passed, 1, "x=0.88,w=0.16 ends exactly at 0.96");
        assert_eq!(report.failures.len(), 2);
    }

    #[test]
    fn subject_alone_marks_hands_checked() {
        let mut frames = FrameSet::new();
        let mut work = frame(2, 1.0);
        work.subject = Some(Point {
            x: Some(0.5),
            y: None,
            frac: None,
        });
        frames.insert(2, vec![work]);
        let report = score_samples(&frames, [2, 3]);
        assert_eq!(report.checked, 1);
        assert_eq!(report.passed, 1);
    }

    #[test]
    fn nonfinite_work_is_invisible() {
        let mut frames = FrameSet::new();
        let mut hands = frame(2, 1.0);
        hands.vivid = Some(Point {
            x: Some(f64::NAN),
            y: None,
            frac: None,
        });
        frames.insert(2, vec![hands]);
        let mut face = frame(1, 2.0);
        face.subject = Some(Point {
            x: Some(f64::INFINITY),
            y: None,
            frac: None,
        });
        frames.insert(1, vec![face]);
        let report = score_samples(&frames, [2, 3]);
        assert_eq!(report.unchecked, 1, "nonfinite hands is unchecked");
        assert_eq!(report.checked, 1, "nonfinite work does not hide a face");
        assert_eq!(report.failures.len(), 1);
    }

    #[test]
    fn a_bad_face_does_not_also_flag_gaze() {
        let mut frames = FrameSet::new();
        let mut clipped = frame(1, 1.0);
        clipped.faces.push(face(0.02, 0.2, Some(0.9)));
        frames.insert(1, vec![clipped]);
        let report = score_samples(&frames, [2, 3]);
        assert_eq!(report.failures.len(), 1);
        assert_eq!(report.failures[0].why, "no speaker face centred in frame");
        assert_eq!(report.failures[0].t, 1.0);
    }

    #[test]
    fn failure_times_round_to_one_decimal() {
        let mut frames = FrameSet::new();
        let mut clipped = frame(1, 1.26);
        clipped.faces.push(face(0.02, 0.2, None));
        frames.insert(1, vec![clipped]);
        let report = score_samples(&frames, [2, 3]);
        assert_eq!(report.failures[0].t, 1.3);
    }

    #[test]
    fn a_looking_away_face_passes_framing_but_flags_gaze() {
        let mut frames = FrameSet::new();
        let mut off = frame(1, 1.0);
        off.faces.push(face(0.5, 0.2, Some(0.3)));
        frames.insert(1, vec![off]);
        let report = score_samples(&frames, [2, 3]);
        assert_eq!(report.passed, 1);
        assert_eq!(report.failures.len(), 1);
        assert_eq!(report.failures[0].why, "speaker looking off-camera (gaze)");
    }
}
