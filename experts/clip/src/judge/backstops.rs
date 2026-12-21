//! Deterministic angle backstops over per-frame CV rows.
//!
//! Ports clipgen's brightness, work-visibility, gaze and cut-in gates. The
//! planner calls these on source-time spans before the final frame snap.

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

/// Speech-activity floors for a face-camera span.  `mouth_motion` is the
/// lower-face ROI pixel change; the fallback `mar` is the landmark ratio.
const FACE_SPEECH_MOTION: f64 = 1.0;
const FACE_SPEECH_MAR: f64 = 0.05;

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
) -> Option<(f64, f64, Option<f64>, bool)> {
    let samples: Vec<&Frame> = rows
        .iter()
        .filter(|frame| at(frame).is_some_and(|t| t >= start - 0.3 && t <= end + 0.3))
        .collect();
    if samples.is_empty() {
        return None;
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
    Some((
        presence,
        frac,
        sharp,
        presence >= 0.35 && frac >= 0.002 && !blurry,
    ))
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

/// Luma standard deviation inside the 9:16 crop window of a span.
///
/// Each sample weights the left/centre/right thirds by how much the tracked
/// window overlaps them (`vivid.x` is the window centre, falling back to 0.5);
/// fewer than three usable samples yield `None`.
fn region_sigma(rows: &[Frame], start: f64, end: f64) -> Option<f64> {
    let mut values = Vec::new();
    for frame in rows {
        let Some(t) = at(frame) else {
            continue;
        };
        if t < start - 0.5 || t > end + 0.5 {
            continue;
        }
        let Some([left, centre, right]) = frame.luma3 else {
            continue;
        };
        if ![left, centre, right].iter().all(|value| value.is_finite()) {
            continue;
        }
        let x = frame
            .vivid
            .as_ref()
            .and_then(|point| point.x)
            .filter(|value| value.is_finite())
            .unwrap_or(0.5);
        let (x0, x1) = (x - 0.158, x + 0.158);
        let overlap = |a: f64, b: f64| (x1.min(b) - x0.max(a)).max(0.0);
        let weights = [
            overlap(0.0, 1.0 / 3.0),
            overlap(1.0 / 3.0, 2.0 / 3.0),
            overlap(2.0 / 3.0, 1.0),
        ];
        let total: f64 = weights.iter().sum();
        if total <= 0.0 {
            continue;
        }
        values.push((weights[0] * left + weights[1] * centre + weights[2] * right) / total);
    }
    if values.len() < 3 {
        return None;
    }
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let variance = values
        .iter()
        .map(|value| (value - mean).powi(2))
        .sum::<f64>()
        / values.len() as f64;
    Some(variance.sqrt())
}

/// Re-angle a span whose crop window pumps (luma sigma > 12) to the steadiest
/// camera covering it, when that camera is steadier than the current one.
fn brightness_avoid(
    spans: Vec<(Seconds, Seconds, u32)>,
    frames: &FrameSet,
    cams: &BTreeMap<u32, u32>,
    per_cam: &PerCam,
) -> Vec<(Seconds, Seconds, u32)> {
    let mut out = Vec::with_capacity(spans.len());
    for (start, end, asset) in spans {
        let Some(cam) = cam_for_asset(cams, asset) else {
            out.push((start, end, asset));
            continue;
        };
        let start_s = nle_core::secs_f64(&start);
        let end_s = nle_core::secs_f64(&end);
        let sigma = frames
            .get(&cam)
            .and_then(|rows| region_sigma(rows, start_s, end_s));
        let Some(sigma) = sigma.filter(|value| *value > 12.0) else {
            out.push((start, end, asset));
            continue;
        };
        let mut alternate = None;
        let mut alternate_sigma = f64::INFINITY;
        for (candidate, candidate_asset) in cams {
            if *candidate == cam {
                continue;
            }
            // Once scores exist only scored, usable cameras are angles; a dead
            // input is perfectly stable and would otherwise win every time.
            if !per_cam.is_empty() && !per_cam.contains_key(candidate) {
                continue;
            }
            if !cam_usable(per_cam, *candidate) {
                continue;
            }
            let Some(rows) = frames.get(candidate) else {
                continue;
            };
            if let Some(value) = region_sigma(rows, start_s, end_s)
                && value < alternate_sigma
            {
                alternate = Some(*candidate_asset);
                alternate_sigma = value;
            }
        }
        let chosen = match alternate {
            Some(candidate) if alternate_sigma < sigma => candidate,
            _ => asset,
        };
        out.push((start, end, chosen));
    }
    out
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
        let Some((_, _, _, usable)) = work_quality(rows, start_s, end_s, sharp_ref(rows)) else {
            // No samples for this span: absence of data, not an empty shot.
            out.push((start, end, asset));
            continue;
        };
        if usable {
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
                    work_quality(rows, start_s, end_s, sharp_ref(rows))?;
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
                let yaws: Vec<f64> = frame
                    .faces
                    .iter()
                    .filter_map(|face| face.yaw)
                    .filter(|yaw| yaw.is_finite())
                    .collect();
                !yaws.is_empty() && yaws.iter().all(|yaw| yaw.abs() > 0.12)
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

fn face_mar(face: &crate::frames::Face) -> Option<f64> {
    face.mar.filter(|value| value.is_finite())
}

fn face_motion(face: &crate::frames::Face) -> Option<f64> {
    face.mouth_motion.filter(|value| value.is_finite())
}

/// Silence shorter than this stays on the face camera instead of flickering.
const MIN_SILENCE_CUT: f64 = 1.5;
/// A speech fragment shorter than this is a backchannel, not a face cut.
const MIN_SPEECH_CUT: f64 = 0.5;

/// Pick the visible work camera for one source window, if any is usable.
pub(crate) fn work_alternate(
    frames: &FrameSet,
    cams: &BTreeMap<u32, u32>,
    face_cam: u32,
    work_cams: [u32; 2],
    start_s: f64,
    end_s: f64,
) -> Option<u32> {
    work_cams
        .iter()
        .copied()
        .filter(|candidate| *candidate != face_cam)
        .filter_map(|candidate| {
            let work_asset = *cams.get(&candidate)?;
            let rows = frames.get(&candidate)?;
            let (presence, frac, _, usable) = work_quality(rows, start_s, end_s, sharp_ref(rows))?;
            usable.then_some((work_asset, presence * frac))
        })
        .max_by(|left, right| left.1.total_cmp(&right.1))
        .map(|(work_asset, _)| work_asset)
}

/// Clip speech intervals to the span, merging overlaps and tiny gaps so a
/// short diarizer pause does not flicker the camera.
fn clipped_speech(speech: &[(Seconds, Seconds)], start_s: f64, end_s: f64) -> Vec<(f64, f64)> {
    let mut windows: Vec<(f64, f64)> = speech
        .iter()
        .filter_map(|(turn_start, turn_end)| {
            let from = nle_core::secs_f64(turn_start).max(start_s);
            let to = nle_core::secs_f64(turn_end).min(end_s);
            (to - from >= MIN_SPEECH_CUT).then_some((from, to))
        })
        .collect();
    windows.sort_by(|left, right| left.0.total_cmp(&right.0));
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (from, to) in windows {
        if let Some(last) = merged.last_mut()
            && from < last.1 + MIN_SILENCE_CUT
        {
            last.1 = last.1.max(to);
        } else {
            merged.push((from, to));
        }
    }
    merged
}

/// Move silent face-camera pieces to the work camera that actually shows the
/// action; keep speech turns on the face camera. With no speech data, fall
/// back to the legacy whole-span MAR/mouth-motion activity check.
fn speaker_activity(
    spans: Vec<(Seconds, Seconds, u32)>,
    frames: &FrameSet,
    cams: &BTreeMap<u32, u32>,
    face_cam: u32,
    work_cams: [u32; 2],
    speech: &[(Seconds, Seconds)],
) -> Vec<(Seconds, Seconds, u32)> {
    let mut out = Vec::with_capacity(spans.len());
    for (start, end, original) in spans {
        let Some(original_cam) = cam_for_asset(cams, original) else {
            out.push((start, end, original));
            continue;
        };
        if original_cam != face_cam {
            out.push((start, end, original));
            continue;
        }
        let Some(rows) = frames.get(&face_cam).map(Vec::as_slice) else {
            out.push((start, end, original));
            continue;
        };
        let start_s = nle_core::secs_f64(&start);
        let end_s = nle_core::secs_f64(&end);
        if speech.is_empty() {
            let in_span =
                |row: &&Frame| at(row).is_some_and(|t| t >= start_s - 0.3 && t <= end_s + 0.3);
            let span_rows: Vec<&Frame> = rows.iter().filter(in_span).collect();
            // Legacy frames without turns: prefer landmark MAR, then fall
            // back to mouth_motion when MAR is absent.
            let has_mar = span_rows.iter().any(|row| {
                row.faces
                    .iter()
                    .any(|face| face.mar.is_some_and(|value| value.is_finite()))
            });
            let signal = if has_mar { face_mar } else { face_motion };
            let mut samples = Vec::new();
            for row in &span_rows {
                for face in &row.faces {
                    if let Some(value) = signal(face) {
                        samples.push(value);
                    }
                }
            }
            let silent = if samples.len() < 3 {
                false
            } else {
                let floor = if has_mar {
                    FACE_SPEECH_MAR
                } else {
                    FACE_SPEECH_MOTION
                };
                !median(samples).is_some_and(|value| value >= floor)
            };
            if silent
                && let Some(work_asset) =
                    work_alternate(frames, cams, face_cam, work_cams, start_s, end_s)
                && work_asset != original
            {
                out.push((start, end, work_asset));
                continue;
            }
            out.push((start, end, original));
            continue;
        }
        let active = clipped_speech(speech, start_s, end_s);
        if active.is_empty() {
            let work = work_alternate(frames, cams, face_cam, work_cams, start_s, end_s)
                .unwrap_or(original);
            out.push((start, end, work));
            continue;
        }
        let push_silence = |out: &mut Vec<(Seconds, Seconds, u32)>, from: f64, to: f64| {
            if to <= from {
                return;
            }
            let asset = if to - from >= MIN_SILENCE_CUT {
                work_alternate(frames, cams, face_cam, work_cams, from, to).unwrap_or(original)
            } else {
                original
            };
            out.push((secs(from), secs(to), asset));
        };
        let mut cursor = start_s;
        for (from, to) in active {
            if from > cursor {
                push_silence(&mut out, cursor, from);
            }
            out.push((secs(from), secs(to), original));
            cursor = to;
        }
        if end_s > cursor {
            push_silence(&mut out, cursor, end_s);
        }
    }
    let mut merged: Vec<(Seconds, Seconds, u32)> = Vec::with_capacity(out.len());
    for (start, end, asset) in out {
        if let Some(last) = merged.last_mut()
            && last.2 == asset
            && last.1 == start
        {
            last.1 = end;
        } else {
            merged.push((start, end, asset));
        }
    }
    merged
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

/// Run the per-frame backstops.
///
/// Every pass reads the same judged spans and the results are layered with
/// clipgen's precedence (gaze > work > brightness > judge). Running one pass
/// on another's output would let a re-angle hide a span from a later pass: a
/// brightness move off a work camera would skip work visibility.
pub(crate) fn apply_backstops(
    spans: Vec<(Seconds, Seconds, u32)>,
    frames: &FrameSet,
    cams: &BTreeMap<u32, u32>,
    per_cam: &PerCam,
    face_cam: u32,
    work_cams: [u32; 2],
    speech: &[(Seconds, Seconds)],
) -> Vec<(Seconds, Seconds, u32)> {
    if frames.is_empty() {
        return spans;
    }
    let original = spans.clone();
    let bright = brightness_avoid(original.clone(), frames, cams, per_cam);
    let work = work_visibility(original.clone(), frames, cams, face_cam, work_cams);
    let gaze = gaze_avoid(original.clone(), frames, cams, per_cam, face_cam, work_cams);
    let mut out: Vec<(Seconds, Seconds, u32)> = Vec::new();
    for (index, (start, end, asset)) in original.into_iter().enumerate() {
        let bright_asset = bright[index].2;
        let work_asset = work[index].2;
        let gaze_asset = gaze[index].2;
        if gaze_asset != asset {
            out.push((start, end, gaze_asset));
            continue;
        }
        // Activity is a splitting pass: run it on the original span so it
        // sees the speech/silence shape, then merge its pieces with the
        // already-layered camera choices by the documented precedence
        // (gaze > activity > work > brightness).
        let pieces = speaker_activity(
            vec![(start, end, asset)],
            frames,
            cams,
            face_cam,
            work_cams,
            speech,
        );
        let face_span = cam_for_asset(cams, asset) == Some(face_cam);
        for (piece_start, piece_end, activity_asset) in pieces {
            let chosen = if activity_asset != asset {
                activity_asset
            } else if face_span && !speech.is_empty() {
                // Turns explicitly keep active speech on the face camera;
                // brightness must not trade those turns for a steady view.
                asset
            } else if work_asset != asset {
                work_asset
            } else {
                bright_asset
            };
            out.push((piece_start, piece_end, chosen));
        }
    }
    cut_in_gate(out, frames, cams, work_cams)
}

#[cfg(test)]
#[path = "backstops_tests.rs"]
mod tests;
