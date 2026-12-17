//! Constrained crop-path optimizer for work-camera pans.
//!
//! Raw centroids are noisy and oscillate with gesturing hands.  This state
//! machine keeps the window still while the smoothed subject stays inside the
//! middle of the frame, suppresses short reversals, and emits hold/ramp keys
//! only for sustained moves.

use nle_core::timeline::{CropKey, Ease};
use nle_core::{Seconds, secs_f64};

use crate::crop::CropWindow;

/// Ignore target drift smaller than this share of the source width.
const WORK_DEADBAND: f64 = 4.0;
/// A move must persist this long before the window follows it.
const WORK_SETTLE: f64 = 0.6;
/// Minimum time between two moves on a work camera.
const WORK_HOLD: f64 = 1.2;
/// A move slides over this many seconds (the last key holds, then ramps).
const WORK_RAMP: f64 = 0.75;
/// Fraction of the crop width kept as a safe margin on each side: the
/// smoothed subject can drift inside this band without causing a pan.
const WORK_SAFE_MARGIN: f64 = 0.25;
/// Persistence required for a reversing move, so a short oscillation cannot
/// flap the crop back and forth.
const WORK_REVERSE_SETTLE: f64 = 2.0;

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

/// Turn smoothed subject-x samples into held/ramped crop keys.
///
/// `samples` are `(source_seconds, subject_x)` pairs, `smoothed` matches them
/// in order.  The window starts centred on the first sample; it holds while
/// the subject stays in the middle half of the crop, and every move uses a
/// one-second-ish hold/ramp with [`WORK_DEADBAND`], [`WORK_SETTLE`],
/// [`WORK_HOLD`], [`WORK_SAFE_MARGIN`] and [`WORK_REVERSE_SETTLE`].
pub(crate) fn work_path_keys(
    samples: &[(f64, f64)],
    smoothed: &[f64],
    base: CropWindow,
    start: f64,
) -> Vec<CropKey> {
    let limit = (100.0 - base.w).max(0.0);
    let target = |x: f64| (x * 100.0 - base.w / 2.0).clamp(0.0, limit);
    let mut current = target(smoothed[0]);
    let mut keys = vec![crop_key_at(0.0, current, base)];
    let mut pending: Option<(f64, f64)> = None;
    let mut last_move = 0.0_f64;
    let mut last_direction = 0_i8;
    for index in 1..samples.len() {
        let at = (samples[index].0 - start).max(0.0);
        let subject_x = smoothed[index];
        let rel = (subject_x * 100.0 - current) / base.w;
        if (WORK_SAFE_MARGIN..=1.0 - WORK_SAFE_MARGIN).contains(&rel) {
            pending = None;
            continue;
        }
        let want = target(subject_x);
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
        let direction = if want > current { 1 } else { -1 };
        let reversing = last_direction != 0 && direction != last_direction;
        let settle = if reversing {
            WORK_REVERSE_SETTLE
        } else {
            WORK_SETTLE
        };
        if at - since < settle || at - last_move < WORK_HOLD {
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
        last_direction = direction;
        pending = None;
    }
    keys
}
