//! Crop-plan helpers: product checks, frame alignment and the effect.
//!
//! The crop window/keys are planned in [`crate::crop`]; this module owns the
//! trust boundary around the analysis product and the plan-time validation
//! that keeps an approved intent from failing when it is applied.

use nle_core::analysis::{AnalysisProduct, ProductResult, SAMPLE_VERSION};
use nle_core::timeline::{CropKey, Ease, Effect};
use nle_core::{Project, Seconds, secs_f64};
use nle_expert_kit::ExpertContext;

use crate::candidate::Candidate;
use crate::crop::{CropWindow, crop_keys_with_side};
use crate::error::Error;
use crate::plan::ClipPlan;
use crate::speakers::Side;
use nle_core::Action;
use serde::{Deserialize, Serialize};

/// Refuse a product that is not fresh subject boxes for this asset.
pub(crate) fn check_crop_product(
    product: &AnalysisProduct,
    asset: &nle_core::Asset,
    project_root: &std::path::Path,
) -> Result<(), Error> {
    if !product.is_compatible(SAMPLE_VERSION) {
        return Err(Error::Invalid(
            "the crop product was sampled by an incompatible version; re-run analysis".into(),
        ));
    }
    match &product.result {
        ProductResult::SubjectBoxes { labels, .. }
            if labels.iter().any(|label| label == "face") => {}
        ProductResult::SubjectBoxes { .. } => {
            return Err(Error::Invalid(
                "the crop product has no `face` label".into(),
            ));
        }
        _ => {
            return Err(Error::Invalid(
                "the crop product is not subject boxes".into(),
            ));
        }
    }
    let path = if asset.path.is_absolute() {
        asset.path.clone()
    } else {
        project_root.join(&asset.path)
    };
    let canonical = std::fs::canonicalize(&path).map_err(|error| Error::Io {
        path: path.clone(),
        detail: error.to_string(),
    })?;
    let recorded = std::path::Path::new(&product.sample.source.source);
    let recorded = if recorded.is_absolute() {
        recorded
    } else {
        std::path::Path::new(&product.sample.source.source_arg)
    };
    let recorded = std::fs::canonicalize(recorded).map_err(|error| Error::Io {
        path: recorded.to_path_buf(),
        detail: error.to_string(),
    })?;
    if recorded != canonical {
        return Err(Error::Invalid(format!(
            "the crop product is for {}, not {}",
            recorded.display(),
            canonical.display()
        )));
    }
    let metadata = std::fs::metadata(&path).map_err(|error| Error::Io {
        path: path.clone(),
        detail: error.to_string(),
    })?;
    let (secs, nanos) = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|elapsed| (elapsed.as_secs(), elapsed.subsec_nanos()))
        .unwrap_or((0, 0));
    let source = &product.sample.source;
    if metadata.len() != source.source_size
        || secs != source.source_mtime_secs
        || nanos != source.source_mtime_nanos
    {
        return Err(Error::Invalid(
            "the crop product is stale; re-run analysis on the current media".into(),
        ));
    }
    Ok(())
}

/// Provenance for a keyed crop.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CropProvenance {
    /// The `a1-...` subject-box product.
    pub analysis: String,
    /// Keys the aligned plan actually carries.
    pub keys: usize,
    /// Human-facing summary.
    pub basis: String,
}

/// Build provenance from the keys `build_plan_with_crop` actually emitted.
pub(crate) fn crop_provenance(hash: &str, plan: &ClipPlan) -> CropProvenance {
    let keys = plan.actions.iter().find_map(|action| match action {
        Action::AddEffect {
            effect: nle_core::timeline::Effect::Crop { keys, .. },
            ..
        } => Some(keys),
        _ => None,
    });
    let (count, basis) = match keys {
        Some(keys) if !keys.is_empty() => {
            let min = keys.iter().map(|key| key.x).fold(f64::INFINITY, f64::min);
            let max = keys
                .iter()
                .map(|key| key.x)
                .fold(f64::NEG_INFINITY, f64::max);
            (
                keys.len(),
                format!("{} keyed window(s), x {min:.1}..{max:.1}", keys.len()),
            )
        }
        _ => (0, "no usable face; centre crop".to_string()),
    };
    CropProvenance {
        analysis: hash.to_string(),
        keys: count,
        basis,
    }
}

/// Align and validate the crop effect for a plan.
pub(crate) fn crop_effect_for(
    width: u32,
    height: u32,
    keys: Vec<CropKey>,
    fps: Option<Seconds>,
) -> Result<Effect, Error> {
    let effect = crop_effect(width, height, align_crop_keys(keys, fps));
    if let Some(error) = effect.validation_error() {
        return Err(Error::Invalid(error.to_string()));
    }
    Ok(effect)
}

/// Speaker-aware steering for the crop: a dominant side/seat plus the
/// per-turn timeline that keeps the window on the speaker who is talking.
#[derive(Debug, Clone, Default)]
pub(crate) struct CropHint {
    /// The dominant speaker's side, when confident.
    pub side: Option<Side>,
    /// Diarized turn windows (camera clock) with the side of that speaker.
    pub segments: Vec<(Seconds, Seconds, Side)>,
    /// That side's seat on the candidate camera, 0..1.
    pub seat: Option<f64>,
    /// Candidate-relative key times and the seat each move *arrives* at, in
    /// timeline order. The planner authors a hold key plus a ramp key at a
    /// turn boundary, so a key time can precede the turn whose seat it holds.
    pub timeline: Vec<(Seconds, f64)>,
}

/// Load the requested crop product, or an empty key list.
pub(crate) fn plan_crop_keys(
    context: &mut ExpertContext,
    analysis: Option<&String>,
    candidate: &Candidate,
    project: &Project,
    crop: Option<(f64, f64)>,
    anchors: &[f64],
    hint: CropHint,
) -> Result<Vec<CropKey>, Error> {
    let keys = match analysis {
        Some(hash) => crop_keys_for(context, hash, candidate, project, crop, anchors, hint.side)?,
        None => match crop {
            Some((scale, shift_x)) => {
                let asset = project
                    .media
                    .iter()
                    .find(|asset| asset.id == candidate.asset)
                    .ok_or_else(|| Error::MissingAsset(candidate.asset_name.clone()))?;
                let (width, height) = asset.video_size().ok_or(Error::NoVideoAsset {
                    asset: candidate.asset,
                })?;
                let base =
                    adjusted_window(CropWindow::portrait_9x16(width, height), scale, shift_x);
                vec![head_key(base)]
            }
            None => Vec::new(),
        },
    };
    // With no measured keys, a confident side and a show seat still place the
    // window on the speaker instead of the centre. A manual crop nudge wins.
    if keys.is_empty() && crop.is_none() {
        let asset = project
            .media
            .iter()
            .find(|asset| asset.id == candidate.asset)
            .ok_or_else(|| Error::MissingAsset(candidate.asset_name.clone()))?;
        let (width, height) = asset.video_size().ok_or(Error::NoVideoAsset {
            asset: candidate.asset,
        })?;
        if let Some(keys) = seat_keys(CropWindow::portrait_9x16(width, height), crop, hint) {
            return Ok(keys);
        }
    }
    Ok(keys)
}

/// The window keys at a confident speaker's per-turn seats, unless a crop
/// nudge wins. A timeline with no turn keys falls back to one static key.
fn seat_keys(base: CropWindow, crop: Option<(f64, f64)>, hint: CropHint) -> Option<Vec<CropKey>> {
    if crop.is_some()
        || !hint
            .side
            .is_some_and(|side| matches!(side, Side::Left | Side::Right))
    {
        return None;
    }
    let mut timeline = hint.timeline;
    if timeline.is_empty() {
        timeline.push((Seconds::from_integer(0), hint.seat?));
    }
    if timeline[0].0 > Seconds::from_integer(0) {
        timeline.insert(0, (Seconds::from_integer(0), timeline[0].1));
    }
    let mut keys = Vec::with_capacity(timeline.len());
    for (at, seat) in timeline {
        let window = window_at_seat(base, seat);
        keys.push(CropKey::of(
            at,
            window.x,
            window.y,
            window.w,
            window.h,
            Ease::Linear,
        ));
    }
    Some(keys)
}

/// Shift a window so its centre sits on `seat` (0..1), clamped in frame.
fn window_at_seat(base: CropWindow, seat: f64) -> CropWindow {
    let mut out = base;
    out.x = (seat * 100.0 - base.w / 2.0).clamp(0.0, 100.0 - base.w);
    out
}

/// Ignore target drift smaller than this share of the source width.
const WORK_DEADBAND: f64 = 4.0;
/// The locked worker's material cluster must remain this visible, otherwise
/// the wide shot follows the cluster nearest the action instead.
const WORK_LOCK_MIN_FRAC: f64 = 0.015;
/// A pale work region must cover this much of the frame to outrank hands.
const WORK_PALE_MIN_FRAC: f64 = 0.006;
/// A move must persist this long before the window follows it.
const WORK_SETTLE: f64 = 0.6;
/// Minimum time between two moves on a work camera.
const WORK_HOLD: f64 = 1.2;
/// A move slides over this many seconds (the last key holds, then ramps).
const WORK_RAMP: f64 = 0.75;
/// A diarized turn shorter than this is a backchannel, not a reason to cut.
const FACE_MIN_TURN: f64 = 0.4;
/// Ignore face-tracking drift smaller than this share of the source width.
const FACE_CUT_DEADBAND: f64 = 2.0;
/// A new face position must hold this long before the face camera cuts to it.
const FACE_CUT_SETTLE: f64 = 0.5;

/// Crop keys that slide the portrait window with the work.
///
/// `motion` rows come from the CV sidecar's changed-pixel centroid (hands,
/// tools, material). A face camera needs [`face_keys_for`] instead: this path
/// is for the hands/work cameras. The busiest camera in the window wins; rows
/// without a centroid or outside the candidate are ignored.
///
/// Gesturing hands are the noisiest signal in a close-up, so targets are
/// median-filtered over five samples, a drift smaller than [`WORK_DEADBAND`]
/// is ignored, a move must persist for [`WORK_SETTLE`] and moves are at least
/// [`WORK_HOLD`] apart. Each move holds the outgoing window then slides over
/// [`WORK_RAMP`] seconds instead of stepping on every sampled frame.
#[cfg(test)]
pub(crate) fn motion_keys(
    frames: &crate::frames::FrameSet,
    candidate: &Candidate,
    width: u32,
    height: u32,
) -> Vec<CropKey> {
    motion_keys_for(
        frames,
        candidate.camera_number(),
        None,
        &[],
        crate::candidate::CropTarget::Material,
        candidate.start,
        candidate.end,
        width,
        height,
    )
}

#[allow(clippy::too_many_arguments)]
/// Motion keys for one source window (a monent of a composite or an angle).
pub(crate) fn motion_keys_for(
    frames: &crate::frames::FrameSet,
    cam: Option<u32>,
    side: Option<Side>,
    segments: &[(Seconds, Seconds, Side)],
    target: crate::candidate::CropTarget,
    window_start: Seconds,
    window_end: Seconds,
    width: u32,
    height: u32,
) -> Vec<CropKey> {
    let start = secs_f64(&window_start);
    let end = secs_f64(&window_end);
    // Work cameras lock onto the worker whose hands move most over the span;
    // per-frame nearest-cluster picks flip between two people. The face
    // camera keeps the per-turn speaker side instead.
    let locked = if side.is_none() {
        let mut left = 0.0;
        let mut right = 0.0;
        let rows: Vec<&crate::frames::Frame> = match cam {
            Some(cam) => frames
                .get(&cam)
                .map(|rows| rows.iter().collect())
                .unwrap_or_default(),
            None => frames.values().flatten().collect(),
        };
        for row in rows {
            let Some(t) = row.t else { continue };
            if t < start || t > end {
                continue;
            }
            let (Some(left_x), Some(right_x), Some(motion_x)) = (
                row.material_left.as_ref().and_then(|point| point.x),
                row.material_right.as_ref().and_then(|point| point.x),
                row.motion.as_ref().and_then(|point| point.x),
            ) else {
                continue;
            };
            let weight = row
                .motion
                .as_ref()
                .and_then(|point| point.frac)
                .unwrap_or(0.0);
            if (left_x - motion_x).abs() <= (right_x - motion_x).abs() {
                left += weight;
            } else {
                right += weight;
            }
        }
        if right > left * 1.2 {
            Some(Side::Right)
        } else if left > right * 1.2 {
            Some(Side::Left)
        } else {
            None
        }
    } else {
        None
    };
    let mut best: Option<(u32, Vec<(f64, f64)>)> = None;
    for (camera, rows) in frames {
        if cam.is_some_and(|want| want != *camera) {
            continue;
        }
        let close_up = {
            let fracs: Vec<f64> = rows
                .iter()
                .filter_map(|row| row.material.as_ref().and_then(|point| point.frac))
                .collect();
            !fracs.is_empty() && fracs.iter().sum::<f64>() / fracs.len() as f64 > 0.08
        };
        let samples: Vec<(f64, f64)> = rows
            .iter()
            .filter_map(|row| {
                let t = row.t?;
                if t < start || t > end {
                    return None;
                }
                // Follow the work itself: warm/material region first (hands
                // and pale strips), then a vivid object, then the raw motion
                // centroid as the last resort.
                // Follow the speaker who is talking at this sample; the
                // dominant side is only the fallback outside a mapped turn.
                let turn_side = segments
                    .iter()
                    .find(|(start, end, _)| t >= secs_f64(start) && t < secs_f64(end))
                    .map(|(_, _, side)| *side)
                    .or(side);
                let motion_x = row.motion.as_ref().and_then(|point| point.x);
                // On a work camera follow the hands that are moving: pick
                // the material cluster nearest the motion centroid. The
                // speaker's side is only meaningful on the face camera.
                let nearest = match (
                    row.material_left.as_ref().and_then(|point| point.x),
                    row.material_right.as_ref().and_then(|point| point.x),
                    motion_x,
                ) {
                    (Some(left), Some(right), Some(motion)) => {
                        if (left - motion).abs() <= (right - motion).abs() {
                            row.material_left.as_ref()
                        } else {
                            row.material_right.as_ref()
                        }
                    }
                    (Some(_), None, _) => row.material_left.as_ref(),
                    (None, Some(_), _) => row.material_right.as_ref(),
                    _ => row.material.as_ref(),
                };
                let effective = turn_side.or(locked);
                // Keep the worker lock while that worker's material is still
                // clearly in frame; when it fades out (frac near zero), follow
                // the cluster nearest the motion instead of panning to empty
                // space on the old side.
                let locked_material = match effective {
                    Some(side @ (Side::Left | Side::Right)) => {
                        let point = if side == Side::Left {
                            row.material_left.as_ref()
                        } else {
                            row.material_right.as_ref()
                        };
                        point.filter(|point| {
                            point.x.is_some() && point.frac.unwrap_or(0.0) >= WORK_LOCK_MIN_FRAC
                        })
                    }
                    _ => None,
                };
                let material = locked_material.or(nearest).or(row.material.as_ref());
                // `vivid` is the saturated work object. A speck of colour is
                // not a subject; require it to cover a little of the frame.
                let vivid = row
                    .vivid
                    .as_ref()
                    .filter(|point| point.frac.is_none_or(|frac| frac >= 0.02));
                // White petals and pale material are the work object, not the
                // hands; prefer a visible pale region to the warm-skin mask.
                let pale = row.pale.as_ref().filter(|point| {
                    point.x.is_some() && point.frac.unwrap_or(0.0) >= WORK_PALE_MIN_FRAC
                });
                let subject_x = row.subject.as_ref().and_then(|point| point.x);
                let x = if target == crate::candidate::CropTarget::Motion {
                    // An explicit motion target still follows the changed
                    // pixels; that is the historical "follow the action" mode.
                    motion_x
                        .or_else(|| pale.and_then(|point| point.x))
                        .or_else(|| material.and_then(|point| point.x))
                        .or_else(|| vivid.and_then(|point| point.x))?
                } else if let Some(x) = subject_x {
                    // A measured subject outranks the hand regions.
                    x
                } else if close_up {
                    // A close-up is already the hands/work: follow the pale
                    // work object first, then the cluster nearest the action
                    // (not the overhead's worker lock and not a stray vivid
                    // speck at the frame edge).
                    pale.and_then(|point| point.x)
                        .or_else(|| nearest.and_then(|point| point.x))
                        .or_else(|| vivid.and_then(|point| point.x))
                        .or_else(|| material.and_then(|point| point.x))
                        .or(motion_x)?
                } else {
                    pale.and_then(|point| point.x)
                        .or_else(|| material.and_then(|point| point.x))
                        .or_else(|| vivid.and_then(|point| point.x))
                        .or(motion_x)?
                };
                x.is_finite().then_some((t, x.clamp(0.0, 1.0)))
            })
            .collect();
        if best
            .as_ref()
            .is_none_or(|(_, current)| samples.len() > current.len())
        {
            best = Some((*camera, samples));
        }
    }
    let Some((_, mut samples)) = best else {
        return Vec::new();
    };
    if samples.len() < 2 {
        return Vec::new();
    }
    samples.sort_by(|a, b| a.0.total_cmp(&b.0));
    // A median over five samples removes a single-frame hand wave without
    // delaying a real, sustained move.
    let xs: Vec<f64> = samples.iter().map(|(_, x)| *x).collect();
    let smoothed = median_filter(&xs, 2);
    let base = CropWindow::portrait_9x16(width, height);
    let limit = (100.0 - base.w).max(0.0);
    let target = |x: f64| (x * 100.0 - base.w / 2.0).clamp(0.0, limit);
    let mut current = target(smoothed[0]);
    let mut keys = vec![crop_key_at(0.0, current, base)];
    let mut pending: Option<(f64, f64)> = None;
    let mut last_move = 0.0_f64;
    for index in 1..samples.len() {
        let at = (samples[index].0 - start).max(0.0);
        let want = target(smoothed[index]);
        if (want - current).abs() <= WORK_DEADBAND {
            pending = None;
            continue;
        }
        match pending {
            Some((_, seen)) if (want - seen).abs() <= WORK_DEADBAND => {}
            _ => pending = Some((at, want)),
        }
        let Some((since, want)) = pending else {
            continue;
        };
        if at - since < WORK_SETTLE || at - last_move < WORK_HOLD {
            continue;
        }
        let last_at = keys.last().map_or(0.0, |key| secs_f64(&key.at));
        let ramp_at = (at - WORK_RAMP).max(last_at);
        if ramp_at > last_at {
            keys.push(crop_key_at(ramp_at, current, base));
        }
        keys.push(crop_key_at(at, want, base));
        current = want;
        last_move = at;
        pending = None;
    }
    keys
}

/// Crop keys for the face camera: hold on the speaker, cut between turns.
///
/// A face camera frames people, not the work. Hands gesture across the shot
/// and the material/motion centroids jump even when nobody changes seat, so
/// this path never pans: it reads the tracked subject (or the detected face on
/// the speaking side), holds that window for each diarized turn, and cuts at
/// the turn boundary. The one-frame move renders as a straight cut; there are
/// no sliding pans on this camera.
#[allow(clippy::too_many_arguments)]
pub(crate) fn face_keys_for(
    frames: &crate::frames::FrameSet,
    cam: Option<u32>,
    side: Option<Side>,
    segments: &[(Seconds, Seconds, Side)],
    window_start: Seconds,
    window_end: Seconds,
    width: u32,
    height: u32,
    frame: Seconds,
) -> Vec<CropKey> {
    let start = secs_f64(&window_start);
    let end = secs_f64(&window_end);
    if end <= start {
        return Vec::new();
    }
    let rows: Vec<&crate::frames::Frame> = match cam {
        Some(cam) => frames
            .get(&cam)
            .map(|rows| rows.iter().collect())
            .unwrap_or_default(),
        None => frames.values().flatten().collect(),
    };
    let side_at = |t: f64| {
        segments
            .iter()
            .find(|(turn_start, turn_end, _)| t >= secs_f64(turn_start) && t < secs_f64(turn_end))
            .map(|(_, _, side)| *side)
            .or(side)
    };
    let samples: Vec<(f64, f64)> = rows
        .iter()
        .filter_map(|row| {
            let t = row.t?;
            if t < start || t > end {
                return None;
            }
            let x = face_sample_x(row, side_at(t))?;
            x.is_finite().then_some((t, x.clamp(0.0, 1.0)))
        })
        .collect();
    if samples.is_empty() {
        return Vec::new();
    }
    let base = CropWindow::portrait_9x16(width, height);
    let limit = (100.0 - base.w).max(0.0);
    let target = |x: f64| (x * 100.0 - base.w / 2.0).clamp(0.0, limit);
    let all_x: Vec<f64> = samples.iter().map(|(_, x)| *x).collect();
    let default_x = target(median(&all_x).unwrap_or(0.5));
    let mut turns: Vec<(f64, f64, f64)> = Vec::new();
    for (turn_start, turn_end, _turn_side) in segments {
        let from = secs_f64(turn_start).max(start);
        let to = secs_f64(turn_end).min(end);
        if to - from < FACE_MIN_TURN {
            continue;
        }
        let turn_x: Vec<f64> = samples
            .iter()
            .filter(|(t, _)| *t >= from && *t < to)
            .map(|(_, x)| *x)
            .collect();
        let Some(x) = median(&turn_x) else {
            continue;
        };
        turns.push((from, to, target(x)));
    }
    turns.sort_by(|left, right| left.0.total_cmp(&right.0));
    let mut current = turns
        .iter()
        .rfind(|(from, to, _)| *from <= start && start < *to)
        .map_or(default_x, |(_, _, x)| *x);
    let mut keys = vec![crop_key_at(0.0, current, base)];
    let frame = secs_f64(&frame).max(0.001);
    for (from, _, x) in turns {
        // A turn that already started (or ended) before the head is
        // represented by `current` at key zero; never retro-cut.
        if from <= start {
            continue;
        }
        if (x - current).abs() < 1.0 {
            current = x;
            continue;
        }
        let at = from - start;
        let last_at = keys.last().map_or(0.0, |key| secs_f64(&key.at));
        if at <= last_at {
            continue;
        }
        // Hold the outgoing window until one frame before the turn, then
        // arrive on the newcomer's first frame: a straight cut, not a pan.
        let hold_at = (at - frame).max(last_at);
        if hold_at > last_at {
            keys.push(crop_key_at(hold_at, current, base));
        }
        keys.push(crop_key_at(at, x, base));
        current = x;
    }
    keys
}

/// Refuse a pan on the face camera: hold the window, then jump when the
/// subject settles somewhere new.
///
/// Smooth subject-box tracking moves x a little on every sample, which reads
/// as a drifting camera on a person. `keys` are clip-relative and sorted; a
/// destination key gets a hold key one frame earlier so the move happens
/// between two frames — a straight cut, never a slide.
pub(crate) fn hard_cut_keys(keys: Vec<CropKey>, frame: Seconds) -> Vec<CropKey> {
    if keys.len() < 2 {
        return keys;
    }
    let template = keys[0].clone();
    let frame = secs_f64(&frame).max(0.001);
    let xs: Vec<f64> = keys.iter().map(|key| key.x).collect();
    let smoothed = median_filter(&xs, 2);
    let mut current = smoothed[0];
    let mut out = vec![cut_key_at(0.0, current, &template)];
    let mut pending: Option<(f64, f64)> = None;
    for index in 1..keys.len() {
        let at = secs_f64(&keys[index].at);
        let want = smoothed[index];
        if (want - current).abs() <= FACE_CUT_DEADBAND {
            pending = None;
            continue;
        }
        match pending {
            Some((_, seen)) if (want - seen).abs() <= FACE_CUT_DEADBAND => {}
            _ => pending = Some((at, want)),
        }
        let Some((since, want)) = pending else {
            continue;
        };
        // A detector that wavers for one sample is not a seat change.
        if at - since < FACE_CUT_SETTLE {
            continue;
        }
        let last_at = out.last().map_or(0.0, |key| secs_f64(&key.at));
        let hold_at = (at - frame).max(last_at);
        if hold_at > last_at {
            out.push(cut_key_at(hold_at, current, &template));
        }
        out.push(cut_key_at(at, want, &template));
        current = want;
        pending = None;
    }
    out
}

/// A linear key at `seconds`, keeping the face camera's fixed window size.
fn cut_key_at(seconds: f64, x: f64, template: &CropKey) -> CropKey {
    CropKey::of(
        Seconds::new((seconds.max(0.0) * 1000.0).round() as i64, 1000),
        x,
        template.y,
        template.w,
        template.h,
        Ease::Linear,
    )
}

/// The subject x on this row: a tracked subject, else a face chosen by the
/// speaking side, else the work regions as a last resort.
fn face_sample_x(row: &crate::frames::Frame, side: Option<Side>) -> Option<f64> {
    if let Some(x) = row.subject.as_ref().and_then(|point| point.x) {
        return Some(x);
    }
    let faces: Vec<(f64, f64)> = row
        .faces
        .iter()
        .filter_map(|face| face.x.map(|x| (x, face.w.unwrap_or(0.0))))
        .collect();
    if !faces.is_empty() {
        let picked = match side {
            Some(Side::Left) => faces.iter().min_by(|a, b| a.0.total_cmp(&b.0)),
            Some(Side::Right) => faces.iter().max_by(|a, b| a.0.total_cmp(&b.0)),
            _ => faces
                .iter()
                .max_by(|a, b| a.1.total_cmp(&b.1).then(a.0.total_cmp(&b.0))),
        };
        if let Some((x, _)) = picked {
            return Some(*x);
        }
    }
    row.material
        .as_ref()
        .and_then(|point| point.x)
        .or_else(|| row.vivid.as_ref().and_then(|point| point.x))
}

/// A linear key at `seconds` (clip-relative) with the base window's size.
fn crop_key_at(seconds: f64, x: f64, base: CropWindow) -> CropKey {
    CropKey::of(
        Seconds::new((seconds.max(0.0) * 1000.0).round() as i64, 1000),
        x,
        base.y,
        base.w,
        base.h,
        Ease::Linear,
    )
}

/// Median of each sample's neighbourhood (inclusive), a robust smoother that
/// a single gesturing hand cannot drag.
fn median_filter(values: &[f64], radius: usize) -> Vec<f64> {
    (0..values.len())
        .map(|index| {
            // Look only backwards at the head: a future sample would drag the
            // first window into a move that has not happened yet.
            let (low, high) = if index < radius {
                (0, index + 1)
            } else {
                (index - radius, (index + radius + 1).min(values.len()))
            };
            median(&values[low..high]).unwrap_or(values[index])
        })
        .collect()
}

fn median(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    Some(sorted[sorted.len() / 2])
}

fn head_key(base: CropWindow) -> CropKey {
    CropKey::of(
        Seconds::from_integer(0),
        base.x,
        base.y,
        base.w,
        base.h,
        Ease::Linear,
    )
}

fn apply_anchors(
    keys: &mut Vec<CropKey>,
    anchors: &[f64],
    start: Seconds,
    end: Seconds,
    base: CropWindow,
) {
    let start_s = secs_f64(&start);
    let duration = secs_f64(&end) - start_s;
    // Pin from the measured follow keys, not from anchors inserted earlier in
    // this loop (otherwise a second anchor can copy the first one's x).
    let measured = keys.clone();
    for at in anchors {
        let rel = at - start_s;
        if rel < 0.0 || rel >= duration {
            continue;
        }
        // The follow curve already measured the subject; pin its nearest
        // sample at the note time instead of letting it drift away.
        let Some(nearest) = measured
            .iter()
            .min_by(|left, right| {
                (secs_f64(&left.at) - rel)
                    .abs()
                    .total_cmp(&(secs_f64(&right.at) - rel).abs())
            })
            .filter(|key| (secs_f64(&key.at) - rel).abs() <= 2.0)
        else {
            continue;
        };
        let x = nearest.x;
        let at = Seconds::new((rel * 1000.0).round() as i64, 1000);
        keys.retain(|key| key.at != at);
        keys.push(CropKey::of(at, x, base.y, base.w, base.h, Ease::Linear));
    }
    keys.sort_by(|left, right| secs_f64(&left.at).total_cmp(&secs_f64(&right.at)));
}

fn shift_keys(keys: &mut [CropKey], shift_x: f64) {
    // `crop_keys` derives x from the face, not the base x; apply the note's
    // horizontal nudge to every key.
    for key in keys {
        key.x = (key.x + shift_x * 100.0).clamp(0.0, 100.0 - key.w);
    }
}

fn adjusted_window(mut base: CropWindow, scale: f64, shift_x: f64) -> CropWindow {
    // CropWindow and CropKey fields are percentages of the source picture;
    // the note's shift is a fraction of the width.
    let w = (base.w * scale).clamp(0.5, 100.0);
    let h = (base.h * scale).clamp(0.5, 100.0);
    let x = (base.x + (base.w - w) / 2.0 + shift_x * 100.0).clamp(0.0, 100.0 - w);
    let y = (base.y + (base.h - h) / 2.0).clamp(0.0, 100.0 - h);
    base.x = x;
    base.y = y;
    base.w = w;
    base.h = h;
    base
}

/// Read and validate a subject-box product and turn it into clip keys.
pub(crate) fn crop_keys_for(
    context: &mut ExpertContext,
    hash: &str,
    candidate: &Candidate,
    project: &Project,
    crop: Option<(f64, f64)>,
    anchors: &[f64],
    side: Option<Side>,
) -> Result<Vec<CropKey>, Error> {
    let asset = project
        .media
        .iter()
        .find(|asset| asset.id == candidate.asset)
        .ok_or_else(|| Error::MissingAsset(candidate.asset_name.clone()))?;
    let (width, height) = asset.video_size().ok_or(Error::NoVideoAsset {
        asset: candidate.asset,
    })?;
    let record = context.analysis_record(hash)?;
    let nle_protocol::AnalysisRecord::Product { product, .. } = record else {
        return Err(Error::Invalid(format!(
            "{hash:?} is a transcript, not a subject-box product"
        )));
    };
    check_crop_product(&product, asset, context.project_root())?;
    let default = CropWindow::portrait_9x16(width, height);
    let base = match crop {
        Some((scale, shift_x)) => adjusted_window(default, scale, shift_x),
        None => default,
    };
    let mut keys = crop_keys_with_side(&product, candidate.start, candidate.end, base, side);
    if let Some((_, shift_x)) = crop {
        if keys.is_empty() {
            return Ok(vec![head_key(base)]);
        }
        shift_keys(&mut keys, shift_x);
    }
    apply_anchors(&mut keys, anchors, candidate.start, candidate.end, base);
    Ok(keys)
}

/// A centre crop to the 9:16 canvas, as percentages of the source picture.
#[cfg(test)]
fn crop_9x16(width: u32, height: u32) -> Effect {
    crop_effect(width, height, Vec::new())
}

/// Put authored key times on the target sequence's frame grid.
///
/// Two authored times can round to the same frame (a turn boundary whose ramp
/// is shorter than a frame). A key is the destination of its move, so the
/// later key wins that frame: dropping it would leave the window on the
/// outgoing seat and lose the pan entirely.
pub(crate) fn align_crop_keys(
    keys: Vec<nle_core::timeline::CropKey>,
    fps: Option<Seconds>,
) -> Vec<nle_core::timeline::CropKey> {
    let Some(fps) = fps else {
        return keys;
    };
    let mut out: Vec<nle_core::timeline::CropKey> = Vec::new();
    for mut key in keys {
        key.at = nle_core::grid_time(Some(&fps), secs_f64(&key.at));
        match out.last_mut() {
            Some(previous) if previous.at == key.at => *previous = key,
            Some(previous) if previous.at > key.at => continue,
            _ => out.push(key),
        }
    }
    out
}

pub(crate) fn crop_effect(
    width: u32,
    height: u32,
    keys: Vec<nle_core::timeline::CropKey>,
) -> Effect {
    let base = CropWindow::portrait_9x16(width, height);
    Effect::Crop {
        x: base.x,
        y: base.y,
        w: base.w,
        h: base.h,
        keys,
        origin: Seconds::from_integer(0),
    }
}

/// The canvas-space crop window for a source whose aspect differs from the
/// output target, or `None` when the source already has that aspect.
///
/// This is only the authored window: the plan compiler follows it with
/// [`crate::reframe::stack_for_crop`], which adds the fit-aware `Offset`/
/// `Scale` placement that maps the window onto the output's visible viewport.
pub(crate) fn reframe_effect(width: u32, height: u32, target: f64) -> Option<Effect> {
    let base = CropWindow::for_aspect(width, height, target);
    if base.is_full() {
        return None;
    }
    Some(Effect::Crop {
        x: base.x,
        y: base.y,
        w: base.w,
        h: base.h,
        keys: vec![head_key(base)],
        origin: Seconds::from_integer(0),
    })
}

#[cfg(test)]
#[path = "crop_plan_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "crop_plan_camera_tests.rs"]
mod camera_tests;
