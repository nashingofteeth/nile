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
        keys.push(CropKey {
            at,
            x: window.x,
            y: window.y,
            w: window.w,
            h: window.h,
            ease: Ease::Linear,
        });
    }
    Some(keys)
}

/// Shift a window so its centre sits on `seat` (0..1), clamped in frame.
fn window_at_seat(base: CropWindow, seat: f64) -> CropWindow {
    let mut out = base;
    out.x = (seat * 100.0 - base.w / 2.0).clamp(0.0, 100.0 - base.w);
    out
}

/// Crop keys that pan the portrait window to follow the moving work.
///
/// `motion` rows come from the CV sidecar's changed-pixel centroid (hands,
/// tools, material). The busiest camera in the window wins; rows without a
/// centroid or outside the candidate are ignored. Targets are smoothed over
/// three samples and clamped so the window never leaves the source.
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
                let material = match effective {
                    Some(Side::Left) => row.material_left.as_ref().or(row.material.as_ref()),
                    Some(Side::Right) => row.material_right.as_ref().or(row.material.as_ref()),
                    _ => nearest,
                };
                let x = if target == crate::candidate::CropTarget::Motion {
                    motion_x
                        .or_else(|| material.and_then(|point| point.x))
                        .or_else(|| row.vivid.as_ref().and_then(|point| point.x))?
                } else if close_up {
                    motion_x
                        .or_else(|| material.and_then(|point| point.x))
                        .or_else(|| row.vivid.as_ref().and_then(|point| point.x))?
                } else {
                    material
                        .and_then(|point| point.x)
                        .or_else(|| row.vivid.as_ref().and_then(|point| point.x))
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
    let base = CropWindow::portrait_9x16(width, height);
    let limit = (100.0 - base.w).max(0.0);
    let target = |x: f64| (x * 100.0 - base.w / 2.0).clamp(0.0, limit);
    let mut keys = Vec::with_capacity(samples.len());
    for index in 0..samples.len() {
        let low = index.saturating_sub(1);
        let high = (index + 2).min(samples.len());
        let mean = samples[low..high]
            .iter()
            .map(|(_, x)| target(*x))
            .sum::<f64>()
            / (high - low) as f64;
        let at = Seconds::new(((samples[index].0 - start) * 1000.0).round() as i64, 1000)
            .max(Seconds::from_integer(0));
        if keys.last().is_some_and(|key: &CropKey| key.at == at) {
            continue;
        }
        keys.push(CropKey {
            at,
            x: mean,
            y: base.y,
            w: base.w,
            h: base.h,
            ease: Ease::Linear,
        });
    }
    if keys
        .first()
        .is_none_or(|key| key.at > Seconds::from_integer(0))
    {
        let x = keys.first().map_or((100.0 - base.w) / 2.0, |key| key.x);
        keys.insert(
            0,
            CropKey {
                at: Seconds::from_integer(0),
                x,
                y: base.y,
                w: base.w,
                h: base.h,
                ease: Ease::Linear,
            },
        );
    }
    keys
}

fn head_key(base: CropWindow) -> CropKey {
    CropKey {
        at: Seconds::from_integer(0),
        x: base.x,
        y: base.y,
        w: base.w,
        h: base.h,
        ease: Ease::Linear,
    }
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
        keys.push(CropKey {
            at,
            x,
            y: base.y,
            w: base.w,
            h: base.h,
            ease: Ease::Linear,
        });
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

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::Asset;
    use nle_core::media::{RawFormat, RawProbe, RawStream};

    #[test]
    fn motion_keys_follow_the_changed_pixels_and_stay_in_frame() {
        use crate::candidate::{Candidate, CandidateSource};
        use crate::frames::{Frame, FrameSet, Point};

        let rows = (0..=10)
            .map(|index| Frame {
                cam: Some(2),
                t: Some(index as f64),
                motion: Some(Point {
                    x: Some(if index < 5 { 0.05 } else { 0.95 }),
                    y: Some(0.5),
                    frac: None,
                }),
                ..Frame::default()
            })
            .collect();
        let mut frames = FrameSet::new();
        frames.insert(2, rows);
        let candidate = Candidate {
            asset: 4,
            asset_name: "cam.mp4".into(),
            start: Seconds::from_integer(0),
            end: Seconds::from_integer(10),
            moments: Vec::new(),
            words: Vec::new(),
            score: 1,
            rationale: String::new(),
            source: CandidateSource::Selection,
        };
        let keys = motion_keys(&frames, &candidate, 1920, 1080);
        assert!(keys.len() >= 2, "{keys:?}");
        let base = CropWindow::portrait_9x16(1920, 1080);
        assert_eq!(keys[0].at, Seconds::from_integer(0));
        assert!(
            keys.iter()
                .all(|key| key.x >= 0.0 && key.x <= 100.0 - base.w + 1e-9),
            "{keys:?}"
        );
        assert!(
            keys.last().expect("a tail key").x > keys[0].x,
            "the window follows the motion: {keys:?}"
        );
    }

    #[test]
    fn the_static_seat_fallback_defers_to_a_crop_nudge() {
        let base = CropWindow::portrait_9x16(1920, 1080);
        let hint = CropHint {
            side: Some(Side::Left),
            seat: Some(0.3),
            segments: Vec::new(),
            timeline: Vec::new(),
        };
        let key = seat_keys(base, None, hint.clone()).expect("a seat key")[0].clone();
        assert!((key.x - (30.0 - base.w / 2.0)).abs() < 1e-9, "{key:?}");
        assert!(
            seat_keys(base, Some((1.0, 0.0)), hint).is_none(),
            "a crop nudge wins"
        );
        assert!(
            seat_keys(
                base,
                None,
                CropHint {
                    side: None,
                    seat: Some(0.3),
                    segments: Vec::new(),
                    timeline: Vec::new(),
                }
            )
            .is_none()
        );
        assert!(
            seat_keys(
                base,
                None,
                CropHint {
                    side: Some(Side::Right),
                    seat: None,
                    segments: Vec::new(),
                    timeline: Vec::new(),
                }
            )
            .is_none()
        );
    }

    #[test]
    fn a_turn_timeline_moves_the_window_between_seats() {
        let base = CropWindow::portrait_9x16(1920, 1080);
        let hint = CropHint {
            side: Some(Side::Left),
            seat: Some(0.3),
            segments: Vec::new(),
            timeline: vec![
                (Seconds::from_integer(0), 0.3),
                (Seconds::from_integer(10), 0.7),
            ],
        };
        let keys = seat_keys(base, None, hint).expect("turn keys");
        assert_eq!(keys.len(), 2);
        assert!((keys[0].x - (30.0 - base.w / 2.0)).abs() < 1e-9);
        assert!((keys[1].x - (70.0 - base.w / 2.0)).abs() < 1e-9);
        assert_eq!(keys[1].at, Seconds::from_integer(10));
    }

    #[test]
    fn a_frame_tie_keeps_the_later_destination_key() {
        let base = CropWindow::portrait_9x16(1920, 1080);
        let key = |at: Seconds, x: f64| CropKey {
            at,
            x,
            y: base.y,
            w: base.w,
            h: base.h,
            ease: Ease::Linear,
        };
        let aligned = align_crop_keys(
            vec![
                key(Seconds::new(1, 100), 10.0),
                key(Seconds::new(14, 1000), 50.0),
            ],
            Some(Seconds::from_integer(30)),
        );
        assert_eq!(aligned.len(), 1, "both authored times are frame zero");
        assert_eq!(aligned[0].at, Seconds::from_integer(0));
        assert_eq!(
            aligned[0].x, 50.0,
            "the later key is the move's destination; the hold key must not win"
        );
    }

    #[test]
    fn a_seat_centres_the_static_window() {
        let base = CropWindow::portrait_9x16(1920, 1080);
        let right = window_at_seat(base, 0.75);
        assert!((right.x - (75.0 - base.w / 2.0)).abs() < 1e-9, "{right:?}");
        let edge = window_at_seat(base, 1.0);
        assert!((edge.x - (100.0 - base.w)).abs() < 1e-9, "{edge:?}");
    }

    #[test]
    fn an_anchor_pins_the_nearest_measured_window() {
        let mut keys = vec![
            CropKey {
                at: Seconds::from_integer(0),
                x: 20.0,
                y: 0.0,
                w: 31.0,
                h: 100.0,
                ease: Ease::Linear,
            },
            CropKey {
                at: Seconds::from_integer(10),
                x: 60.0,
                y: 0.0,
                w: 31.0,
                h: 100.0,
                ease: Ease::Linear,
            },
        ];
        let base = CropWindow {
            x: 0.0,
            y: 0.0,
            w: 31.0,
            h: 100.0,
        };
        apply_anchors(
            &mut keys,
            &[1.0],
            Seconds::from_integer(0),
            Seconds::from_integer(20),
            base,
        );
        assert_eq!(keys.len(), 3);
        let anchored = keys
            .iter()
            .find(|key| secs_f64(&key.at) == 1.0)
            .expect("anchor");
        assert_eq!(anchored.x, 20.0, "nearest measured x");
    }

    #[test]
    fn anchors_use_measured_keys_and_respect_reach_and_duplicates() {
        let mut keys = vec![
            CropKey {
                at: Seconds::from_integer(0),
                x: 20.0,
                y: 0.0,
                w: 31.0,
                h: 100.0,
                ease: Ease::Linear,
            },
            CropKey {
                at: Seconds::from_integer(3),
                x: 60.0,
                y: 0.0,
                w: 31.0,
                h: 100.0,
                ease: Ease::Linear,
            },
        ];
        let base = CropWindow {
            x: 0.0,
            y: 0.0,
            w: 31.0,
            h: 100.0,
        };
        apply_anchors(
            &mut keys,
            &[1.2, 1.6],
            Seconds::from_integer(0),
            Seconds::from_integer(10),
            base,
        );
        let x_at = |at: f64| {
            keys.iter()
                .find(|key| (secs_f64(&key.at) - at).abs() < 1e-9)
                .map(|key| key.x)
        };
        assert_eq!(x_at(1.2), Some(20.0));
        assert_eq!(x_at(1.6), Some(60.0), "nearest measured, not the anchor");

        let mut keys = vec![CropKey {
            at: Seconds::from_integer(0),
            x: 20.0,
            y: 0.0,
            w: 31.0,
            h: 100.0,
            ease: Ease::Linear,
        }];
        apply_anchors(
            &mut keys,
            &[5.0],
            Seconds::from_integer(0),
            Seconds::from_integer(10),
            base,
        );
        assert_eq!(keys.len(), 1, "beyond the 2 s reach");

        apply_anchors(
            &mut keys,
            &[0.0],
            Seconds::from_integer(0),
            Seconds::from_integer(10),
            base,
        );
        assert_eq!(keys.len(), 1, "the head is replaced, not duplicated");
        assert_eq!(keys[0].x, 20.0);
    }

    #[test]
    fn a_crop_note_shift_moves_and_clamps_keys() {
        let mut keys = vec![CropKey {
            at: Seconds::from_integer(0),
            x: 34.0,
            y: 0.0,
            w: 31.0,
            h: 100.0,
            ease: Ease::Linear,
        }];
        shift_keys(&mut keys, 0.05);
        assert!((keys[0].x - 39.0).abs() < 1e-9);
        shift_keys(&mut keys, 1.0);
        assert!((keys[0].x - 69.0).abs() < 1e-9, "clamped to 100 - w");
    }

    #[test]
    fn adjusted_window_scales_a_1080p_source() {
        let base = CropWindow::portrait_9x16(1920, 1080);
        let tighter = adjusted_window(base, 0.9, 0.0);
        assert!((tighter.w - 28.4765625).abs() < 1e-9);
        assert!((tighter.h - 90.0).abs() < 1e-9);
    }

    #[test]
    fn a_crop_product_must_be_fresh_and_for_this_asset() {
        let dir = tempfile::tempdir().expect("temp dir");
        let media = dir.path().join("cam_a.mp4");
        std::fs::write(&media, b"media").expect("write media");
        let metadata = std::fs::metadata(&media).expect("metadata");
        let modified = metadata.modified().expect("mtime");
        let elapsed = modified
            .duration_since(std::time::UNIX_EPOCH)
            .expect("post-epoch");
        let asset = Asset {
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
                    duration: Some("6".into()),
                    ..RawFormat::default()
                },
            },
        };
        let mut product = crate::crop::test_product(&[(0.2, 0.1)]);
        product.sample.source.source = media.to_string_lossy().into_owned();
        product.sample.source.source_arg = media.to_string_lossy().into_owned();
        product.sample.source.source_size = metadata.len();
        product.sample.source.source_mtime_secs = elapsed.as_secs();
        product.sample.source.source_mtime_nanos = elapsed.subsec_nanos();
        assert!(check_crop_product(&product, &asset, dir.path()).is_ok());

        std::fs::create_dir(dir.path().join("other")).expect("other dir");
        std::fs::write(dir.path().join("other/cam_a.mp4"), b"media").expect("other media");
        let mut other_asset = asset.clone();
        other_asset.path = "other/cam_a.mp4".into();
        assert!(
            check_crop_product(&product, &other_asset, dir.path()).is_err(),
            "the same basename in another directory is not the same asset"
        );

        product.sample.source.source_size += 1;
        assert!(check_crop_product(&product, &asset, dir.path()).is_err());
        product.sample.source.source_size = metadata.len();
        product.sample.source.source = "other.mp4".into();
        product.sample.source.source_arg = "other.mp4".into();
        assert!(check_crop_product(&product, &asset, dir.path()).is_err());
        product.sample.source.source = media.to_string_lossy().into_owned();
        product.sample.source.source_arg = media.to_string_lossy().into_owned();
        product.result = ProductResult::MeanLuma {
            luma_milli: vec![1],
        };
        assert!(check_crop_product(&product, &asset, dir.path()).is_err());
        product.result = ProductResult::SubjectBoxes {
            grid: nle_core::analysis::SampleGrid {
                start: Seconds::from_integer(0),
                fps: Seconds::from_integer(10),
                width: 640,
                height: 360,
            },
            labels: vec!["person".into()],
            floor_milli: 500,
            frames: vec![nle_core::analysis::FrameBoxes {
                index: 0,
                boxes: Vec::new(),
            }],
        };
        assert!(check_crop_product(&product, &asset, dir.path()).is_err());
    }

    #[test]
    fn crop_9x16_centres_a_4x3_source() {
        let Effect::Crop { x, y, w, h, .. } = crop_9x16(320, 240) else {
            panic!("a crop effect");
        };
        assert!((x - 28.906_25).abs() < 1e-9, "x was {x}");
        assert_eq!(y, 0.0);
        assert!((w - 42.187_5).abs() < 1e-9, "w was {w}");
        assert_eq!(h, 100.0);
    }

    #[test]
    fn crop_9x16_centres_a_1080p_source() {
        let Effect::Crop { x, y, w, h, .. } = crop_9x16(1920, 1080) else {
            panic!("a crop effect");
        };
        assert!((x - 34.179_687_5).abs() < 1e-9, "x was {x}");
        assert_eq!(y, 0.0);
        assert!((w - 31.640_625).abs() < 1e-9, "w was {w}");
        assert_eq!(h, 100.0);
    }
}

#[cfg(test)]
mod camera_tests {
    use super::*;
    use crate::frames::{Frame, FrameSet, Point};

    #[test]
    fn the_moving_side_wins_on_a_work_camera() {
        use crate::frames::Point;
        let mut frames = FrameSet::new();
        frames.insert(
            2,
            (0..4)
                .map(|index| Frame {
                    cam: Some(2),
                    t: Some(index as f64),
                    material_left: Some(Point {
                        x: Some(0.2),
                        y: Some(0.5),
                        frac: Some(0.2),
                    }),
                    material_right: Some(Point {
                        x: Some(0.8),
                        y: Some(0.5),
                        frac: Some(0.1),
                    }),
                    motion: Some(Point {
                        x: Some(0.7),
                        y: Some(0.5),
                        frac: None,
                    }),
                    ..Frame::default()
                })
                .collect(),
        );
        let keys = motion_keys_for(
            &frames,
            Some(2),
            None,
            &[],
            crate::candidate::CropTarget::Material,
            Seconds::from_integer(0),
            Seconds::from_integer(4),
            1920,
            1080,
        );
        let base = CropWindow::portrait_9x16(1920, 1080);
        assert!(
            (keys.last().expect("tail").x - (80.0 - base.w / 2.0)).abs() < 0.5,
            "the moving right hand drives the crop: {keys:?}"
        );
    }

    #[test]
    fn a_close_up_camera_follows_motion_not_material_clusters() {
        let mut frames = FrameSet::new();
        frames.insert(
            3,
            (0..4)
                .map(|index| Frame {
                    cam: Some(3),
                    t: Some(index as f64),
                    material: Some(Point {
                        x: Some(0.9),
                        y: Some(0.5),
                        frac: Some(0.2),
                    }),
                    motion: Some(Point {
                        x: Some(0.2),
                        y: Some(0.5),
                        frac: None,
                    }),
                    ..Frame::default()
                })
                .collect(),
        );
        let keys = motion_keys_for(
            &frames,
            Some(3),
            Some(Side::Right),
            &[],
            crate::candidate::CropTarget::Material,
            Seconds::from_integer(0),
            Seconds::from_integer(4),
            1920,
            1080,
        );
        let base = CropWindow::portrait_9x16(1920, 1080);
        assert!(
            (keys.last().expect("tail").x - (20.0 - base.w / 2.0)).abs() < 0.5,
            "a close-up follows motion: {keys:?}"
        );
    }

    #[test]
    fn material_center_wins_over_motion() {
        let mut frames = FrameSet::new();
        frames.insert(
            2,
            (0..4)
                .map(|index| Frame {
                    cam: Some(2),
                    t: Some(index as f64),
                    material: Some(Point {
                        x: Some(0.9),
                        y: Some(0.5),
                        frac: Some(0.02),
                    }),
                    motion: Some(Point {
                        x: Some(0.1),
                        y: Some(0.5),
                        frac: None,
                    }),
                    ..Frame::default()
                })
                .collect(),
        );
        let keys = motion_keys_for(
            &frames,
            Some(2),
            None,
            &[],
            crate::candidate::CropTarget::Material,
            Seconds::from_integer(0),
            Seconds::from_integer(4),
            1920,
            1080,
        );
        let base = CropWindow::portrait_9x16(1920, 1080);
        assert!(
            (keys.last().expect("tail").x - (100.0 - base.w)).abs() < 0.5,
            "the material centre drives the crop: {keys:?}"
        );
    }

    #[test]
    fn motion_keys_can_pick_one_camera_from_a_merged_sheet() {
        let mut frames = FrameSet::new();
        frames.insert(
            1,
            (0..8)
                .map(|index| Frame {
                    cam: Some(1),
                    t: Some(index as f64),
                    motion: Some(Point {
                        x: Some(0.1),
                        y: Some(0.5),
                        frac: None,
                    }),
                    ..Frame::default()
                })
                .collect(),
        );
        frames.insert(
            2,
            (0..4)
                .map(|index| Frame {
                    cam: Some(2),
                    t: Some(index as f64 * 2.0),
                    motion: Some(Point {
                        x: Some(0.9),
                        y: Some(0.5),
                        frac: None,
                    }),
                    ..Frame::default()
                })
                .collect(),
        );
        let keys = motion_keys_for(
            &frames,
            Some(2),
            None,
            &[],
            crate::candidate::CropTarget::Material,
            Seconds::from_integer(0),
            Seconds::from_integer(10),
            1920,
            1080,
        );
        assert!(!keys.is_empty());
        let base = CropWindow::portrait_9x16(1920, 1080);
        assert!((keys.last().expect("tail").x - (100.0 - base.w)).abs() < 0.5);
    }
}
