//! Source-windowed crop nudges applied to authored crop keys.
//!
//! Crop feedback notes are bound to their containing shot's source range; this
//! layer overlays those nudges after the base crop curve is built, leaving
//! keys outside the corrected range untouched.

use nle_core::timeline::{CropKey, Ease};
use nle_core::{Seconds, secs_f64};

use crate::crop::CropWindow;
use crate::pins::CropAdjust;

/// One crop nudge clipped to candidate-relative seconds.
struct LocalAdjust<'a> {
    start: f64,
    end: f64,
    adjust: &'a CropAdjust,
}

fn seconds_from_f64(value: f64) -> Seconds {
    Seconds::new((value.max(0.0) * 1_000_000.0).round() as i64, 1_000_000)
}

fn key_window(key: &CropKey) -> CropWindow {
    let params = key.params;
    CropWindow {
        x: params.x,
        y: params.y,
        w: params.w,
        h: params.h,
    }
}

/// Evaluate the authored crop-key curve at a clip-relative time.
fn crop_window_at(keys: &[CropKey], at: Seconds) -> Option<CropWindow> {
    let first = keys.first()?;
    if at <= first.at {
        return Some(key_window(first));
    }
    for pair in keys.windows(2) {
        if at >= pair[0].at && at <= pair[1].at {
            let span = secs_f64(&pair[1].at) - secs_f64(&pair[0].at);
            if span <= 0.0 {
                return Some(key_window(&pair[1]));
            }
            let mut fraction = (secs_f64(&at) - secs_f64(&pair[0].at)) / span;
            if pair[1].ease == Ease::Smoothstep {
                fraction = fraction * fraction * (3.0 - 2.0 * fraction);
            }
            let a = key_window(&pair[0]);
            let b = key_window(&pair[1]);
            return Some(CropWindow {
                x: a.x + (b.x - a.x) * fraction,
                y: a.y + (b.y - a.y) * fraction,
                w: a.w + (b.w - a.w) * fraction,
                h: a.h + (b.h - a.h) * fraction,
            });
        }
    }
    keys.last().map(key_window)
}

fn adjusted_crop_window(mut window: CropWindow, adjust: &CropAdjust) -> CropWindow {
    let w = (window.w * adjust.scale).clamp(0.5, 100.0);
    let h = (window.h * adjust.scale).clamp(0.5, 100.0);
    let centre_x = window.x + window.w / 2.0 + adjust.shift_x * 100.0;
    let centre_y = window.y + window.h / 2.0;
    window.x = (centre_x - w / 2.0).clamp(0.0, 100.0 - w);
    window.y = (centre_y - h / 2.0).clamp(0.0, 100.0 - h);
    window.w = w;
    window.h = h;
    window
}

/// Apply source-windowed crop nudges to a span's crop keys.
///
/// A note on one shot keeps its source range (`[start, end)` on `asset`), so
/// reshaping one shot never shifts a neighbouring shot.  Interior boundaries
/// hold the old window for one frame, then move, and hold the new window one
/// frame before returning to the next shot's curve.  Windowless entries are
/// legacy whole-span adjustments and apply everywhere.
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_crop_adjusts(
    keys: &mut Vec<CropKey>,
    adjustments: &[CropAdjust],
    asset: u32,
    source_start: Seconds,
    source_end: Seconds,
    width: u32,
    height: u32,
    frame: Seconds,
) {
    let span_start = secs_f64(&source_start);
    let span_end = secs_f64(&source_end);
    let duration = span_end - span_start;
    if duration <= 0.0 || adjustments.is_empty() {
        return;
    }
    let ranges: Vec<LocalAdjust<'_>> = adjustments
        .iter()
        .filter_map(|adjust| {
            if adjust.asset.is_some_and(|value| value != asset) {
                return None;
            }
            let start = adjust.start.unwrap_or(span_start).max(span_start);
            let end = adjust.end.unwrap_or(span_end).min(span_end);
            (end > start).then_some(LocalAdjust {
                start: start - span_start,
                end: end - span_start,
                adjust,
            })
        })
        .collect();
    if ranges.is_empty() {
        return;
    }
    if keys.is_empty() {
        let base = CropWindow::portrait_9x16(width, height);
        keys.push(CropKey::of(
            Seconds::from_integer(0),
            base.x,
            base.y,
            base.w,
            base.h,
            Ease::Linear,
        ));
    }
    let frame_seconds = secs_f64(&frame).max(0.001);
    let mut times: Vec<f64> = keys.iter().map(|key| secs_f64(&key.at)).collect();
    for range in &ranges {
        if range.start > 1e-9 {
            times.push((range.start - frame_seconds).max(0.0));
            times.push(range.start);
        }
        if range.end < duration - 1e-9 {
            times.push((range.end - frame_seconds).max(range.start));
            times.push(range.end);
        }
    }
    times.sort_by(f64::total_cmp);
    times.dedup_by(|left, right| (*left - *right).abs() < 1e-9);
    let mut out = Vec::with_capacity(times.len());
    for at in times {
        let seconds = seconds_from_f64(at);
        let Some(mut window) = crop_window_at(keys, seconds) else {
            continue;
        };
        for range in &ranges {
            if at >= range.start - 1e-9
                && (at < range.end - 1e-9
                    || (range.end >= duration - 1e-9 && at <= duration + 1e-9))
            {
                window = adjusted_crop_window(window, range.adjust);
            }
        }
        let ease = keys
            .iter()
            .find(|key| (secs_f64(&key.at) - at).abs() < 1e-9)
            .map_or(Ease::Linear, |key| key.ease);
        out.push(CropKey::of(
            seconds, window.x, window.y, window.w, window.h, ease,
        ));
    }
    out.sort_by(|left, right| secs_f64(&left.at).total_cmp(&secs_f64(&right.at)));
    *keys = out;
}

#[cfg(test)]
#[path = "crop_adjust_tests.rs"]
mod tests;
