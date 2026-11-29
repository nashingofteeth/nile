//! Keyed-crop planning: the pass plan the exporter renders and the CV checks
//! sample, plus the clip methods that re-base, cut and retime those keys.

use super::{Clip, CropKey, Effect};
use crate::time::{Seconds, checked_add, checked_div, checked_mul, checked_sub, secs_f64};

/// A resolved crop window, in percentages.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CropWindow {
    /// Window x, as a percentage of the source width.
    pub x: f64,
    /// Window y, as a percentage of the source height.
    pub y: f64,
    /// Window width, as a percentage of the source width.
    pub w: f64,
    /// Window height, as a percentage of the source height.
    pub h: f64,
}

impl Effect {
    /// The crop window at clip-relative timeline `at`, sampled from the same
    /// [`crop_passes`] plan the exporter renders. `duration` only limits which
    /// passes are rendered: a key past the clip end is still an interpolation
    /// endpoint, so a pass crossing the end keeps its authored slope and is
    /// merely cut at `render_end`.
    ///
    /// Before the head ramp the static window is returned (a head extension
    /// has no rendered frame there); after the last pass the final window is
    /// held by [`CropPass::window_at`]. A key exactly at `at` returns its own
    /// window even at the clip end, where no rendered pass starts: a
    /// split/trim there re-bases onto that key's size.
    pub fn crop_window_at(&self, at: Seconds, duration: Seconds) -> Option<CropWindow> {
        let Effect::Crop { x, y, w, h, keys } = self else {
            return None;
        };
        // A key exactly at the sampled time is the state at that instant. It
        // matters at the clip end: the renderer starts no pass for a key at
        // `duration`, but a split/trim landing there re-bases the right-hand
        // clip onto that key's own size.
        if let Some(key) = keys.iter().find(|key| key.at == at) {
            return Some(CropWindow {
                x: key.x,
                y: key.y,
                w: key.w,
                h: key.h,
            });
        }
        if at <= Seconds::from_integer(0) {
            return Some(CropWindow {
                x: *x,
                y: *y,
                w: *w,
                h: *h,
            });
        }
        crop_passes(self, duration)
            .iter()
            .rev()
            .find(|pass| pass.start <= at)
            .map(|pass| pass.window_at(at))
    }
}

/// One planned keyed-crop pass, in clip-relative timeline seconds. `x`/`y`
/// interpolate from `(x0, y0)` to `(x1, y1)` over `[start, end)` while `w`/`h`
/// stay constant: the renderer steps size at a key, it does not interpolate
/// it.
///
/// `render_end` is where the pass stops rendering — `end` capped at the clip
/// duration. A cut keeps the authored key list, so a pass may interpolate
/// past the clip end; the renderer keeps the same expression and only stops
/// at `render_end`, which makes the left half of a split frame-identical to
/// the un-cut clip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CropPass {
    /// Inclusive start on the clip-relative timeline.
    pub start: Seconds,
    /// Exclusive interpolation endpoint on the clip-relative timeline. This
    /// can be past the clip end; [`CropPass::window_at`] ramps toward it.
    pub end: Seconds,
    /// Exclusive render end: `end` capped at the clip duration.
    pub render_end: Seconds,
    /// Window x at `start`.
    pub x0: f64,
    /// Window y at `start`.
    pub y0: f64,
    /// Window x at `end`.
    pub x1: f64,
    /// Window y at `end`.
    pub y1: f64,
    /// Constant window width for the pass.
    pub w: f64,
    /// Constant window height for the pass.
    pub h: f64,
}

impl CropPass {
    /// The window at `at`, clamped to the pass. A caller sampling a point
    /// only needs the pass containing it, but clamping keeps an out-of-range
    /// sample honest instead of extrapolating.
    ///
    /// This is the **raw** plan window: between a key and a differently sized
    /// next key x/y can overhang the canvas. A caller that writes the window
    /// back as a key, renders the frame, or judges it in a CV check must run
    /// `clamp_crop_window`.
    pub fn window_at(&self, at: Seconds) -> CropWindow {
        let zero = Seconds::from_integer(0);
        let one = Seconds::from_integer(1);
        let span = self.end - self.start;
        let fraction = if span > zero {
            checked_sub(&at, &self.start)
                .and_then(|elapsed| checked_div(&elapsed, &span))
                .map(|fraction| fraction.clamp(zero, one))
                .unwrap_or(one)
        } else {
            one
        };
        CropWindow {
            x: interpolate(self.x0, self.x1, fraction),
            y: interpolate(self.y0, self.y1, fraction),
            w: self.w,
            h: self.h,
        }
    }
}

/// A finite `f64` as the exact rational it denotes, or `None` when it is not
/// finite or its reduced binary denominator does not fit [`Seconds`]. Crop
/// window coordinates are bounded percentages; a very small value (below
/// `2^-10` with an odd mantissa) can still be too fine and takes the f64
/// fallback.
fn exact_ratio(value: f64) -> Option<Seconds> {
    if !value.is_finite() {
        return None;
    }
    if value == 0.0 {
        return Some(Seconds::from_integer(0));
    }
    let bits = value.to_bits();
    let sign = if bits >> 63 == 0 { 1 } else { -1 };
    let biased = ((bits >> 52) & 0x7ff) as i32;
    let mantissa = bits & ((1u64 << 52) - 1);
    // The binary exponent: a normal double is `1.mantissa * 2^(biased - 1023)`,
    // a subnormal `mantissa * 2^-1074`.
    let (mut mantissa, mut shift) = if biased == 0 {
        (mantissa, -1074)
    } else {
        (mantissa | (1u64 << 52), biased - 1075)
    };
    // Strip the mantissa's trailing zeros first: a tiny exact dyadic such as
    // `1/2048` has a raw shift of -63 but reduces to a denominator `Seconds`
    // holds. Values whose reduced denominator is still finer than 2^62 (or
    // whose numerator is too wide) fall back to f64.
    let trailing = mantissa.trailing_zeros() as i32;
    mantissa >>= trailing;
    shift += trailing;
    if !(-62..=62).contains(&shift) {
        return None;
    }
    let numer = sign * i64::try_from(mantissa).ok()?;
    let (numer, denom) = if shift >= 0 {
        (i128::from(numer) << shift, 1)
    } else {
        (i128::from(numer), 1i128 << -shift)
    };
    Some(Seconds::new(
        i64::try_from(numer).ok()?,
        i64::try_from(denom).ok()?,
    ))
}

/// Affine interpolation of two authored endpoints at an exact rational
/// `fraction` of a pass, converted to `f64` at the end.
///
/// Sampling in `f64` (`x0 + (x1 - x0) * (elapsed / span)`) double-rounds:
/// `elapsed / span` is inexact even when the percentage lands on a
/// half-integer, and a split's right half then re-bases its head key one ulp
/// off the authored line. Evaluating the product as exact rationals keeps the
/// sampled window exact until the final `secs_f64` conversion, so a re-based
/// right half renders the same pixels as the un-cut clip for the documented
/// 24/30 fps cuts (their reduced pairs fit 53 bits, so that conversion is
/// correctly rounded).
///
/// Falls back to the f64 expression when a coordinate's reduced binary
/// denominator does not fit `Seconds` (a very small percentage); that value is
/// still within one ulp.
fn interpolate(x0: f64, x1: f64, fraction: Seconds) -> f64 {
    match exact_interpolate(x0, x1, fraction) {
        Some(value) => secs_f64(&value),
        None => x0 + (x1 - x0) * secs_f64(&fraction),
    }
}

/// The exact affine value of [`interpolate`], or `None` when a coordinate is
/// not finite or an intermediate rational does not fit [`Seconds`].
fn exact_interpolate(x0: f64, x1: f64, fraction: Seconds) -> Option<Seconds> {
    let a = exact_ratio(x0)?;
    let b = exact_ratio(x1)?;
    let delta = checked_sub(&b, &a)?;
    checked_add(&a, &checked_mul(&delta, &fraction)?)
}

/// The keyed-crop pass plan the exporter renders and the CV checks sample.
/// Returns one pass for a static crop, otherwise a base→first-key head ramp,
/// one pass per key pair (constant size, interpolated x/y) and the last
/// window held to `duration` only when the last key is before it.
///
/// Keys are expected valid: `Effect::validation_error` rejects negatives and
/// non-increasing offsets before a project loads or saves, so this planner
/// debug-asserts that assumption (before sorting) instead of silently
/// dropping the head ramp. Key times are **not** clamped to `duration`: a key
/// at/past the end is the previous pass's interpolation endpoint, rendered
/// only up to the clip end. A first key past the end still defines the head
/// ramp (cut at the end) instead of holding the base.
pub fn crop_passes(effect: &Effect, duration: Seconds) -> Vec<CropPass> {
    let Effect::Crop { x, y, w, h, keys } = effect else {
        return Vec::new();
    };
    let base = CropWindow {
        x: *x,
        y: *y,
        w: *w,
        h: *h,
    };
    let keys: Vec<&CropKey> = keys.iter().collect();
    let zero = Seconds::from_integer(0);
    debug_assert!(
        keys.iter().all(|key| key.at >= zero),
        "crop key before the clip head: validation must reject it"
    );
    debug_assert!(
        keys.windows(2).all(|pair| pair[0].at < pair[1].at),
        "crop keys must be strictly increasing: validation must reject it"
    );
    // Valid callers already hand us sorted keys; sorting here keeps a release
    // build with a corrupt in-memory effect from emitting passes out of order.
    let mut keys = keys;
    keys.sort_by_key(|key| key.at);
    keyed_passes(base, &keys, duration)
}

/// The actual plan over an ordered key slice. Kept separate from
/// [`crop_passes`] so the release-safe negative-start skip can be tested
/// without tripping the debug assertion above.
pub(super) fn keyed_passes(
    base: CropWindow,
    keys: &[&CropKey],
    duration: Seconds,
) -> Vec<CropPass> {
    let zero = Seconds::from_integer(0);
    let Some(first) = keys.first() else {
        return vec![CropPass {
            start: zero,
            end: duration,
            render_end: duration,
            x0: base.x,
            y0: base.y,
            x1: base.x,
            y1: base.y,
            w: base.w,
            h: base.h,
        }];
    };
    let mut passes = Vec::new();
    if first.at > zero {
        // The base ramps toward the first key. A key past the end still
        // defines that ramp; only the rendering stops at the clip end.
        let render_end = first.at.min(duration);
        if render_end > zero {
            passes.push(CropPass {
                start: zero,
                end: first.at,
                render_end,
                x0: base.x,
                y0: base.y,
                x1: first.x,
                y1: first.y,
                w: base.w,
                h: base.h,
            });
        }
    }
    for (index, key) in keys.iter().enumerate() {
        // Defence in depth for a corrupt in-memory effect (validation runs at
        // load/save and at the edit boundary): never emit a negative trim.
        if key.at < zero || key.at >= duration {
            continue;
        }
        // A key at/past the end terminates this pass's interpolation but
        // never starts one; the renderer cuts it at `render_end`.
        let end = keys.get(index + 1).map(|next| next.at).unwrap_or(duration);
        if end <= key.at {
            continue;
        }
        let (x1, y1) = keys
            .get(index + 1)
            .map(|next| (next.x, next.y))
            .unwrap_or((key.x, key.y));
        passes.push(CropPass {
            start: key.at,
            end,
            render_end: end.min(duration),
            x0: key.x,
            y0: key.y,
            x1,
            y1,
            w: key.w,
            h: key.h,
        });
    }
    passes
}

/// Pull a sampled window inside the frame on both axes. A pass keeps the
/// starting key's size while x/y interpolate toward a differently sized next
/// key, so the sampled rectangle can overhang the canvas; writing that window
/// back as a key would make `Effect::validation_error` reject the edit.
pub(crate) fn clamp_crop_window(window: CropWindow) -> CropWindow {
    CropWindow {
        x: window.x.clamp(0.0, (100.0 - window.w).max(0.0)),
        y: window.y.clamp(0.0, (100.0 - window.h).max(0.0)),
        w: window.w,
        h: window.h,
    }
}

impl Clip {
    /// Re-base crop keys after `removed` timeline seconds disappear from the
    /// head (negative grows it). The value at the new head becomes the key at
    /// 0, so a split or trim does not restart the animation from the old base.
    /// A static crop (no keys) stays static: turning its base window into a
    /// key would make it keyed, and a keyed crop cannot share a clip with
    /// another effect.
    ///
    /// `duration` is the *pre-cut* clip duration: callers have already
    /// adjusted `asset_in`, so `self.duration()` alone is too short and would
    /// compress a pass that ended at the old end. The explicit argument is
    /// intentional, not a compatibility shim: pre-cut sampling is a
    /// compile-time obligation at every call site.
    ///
    /// The right half keeps every key after the cut: they are the remaining
    /// plan shifted by `removed`, so raw x/y keep the same ramp and only the
    /// new head key is sampled. A left cut needs nothing here — it keeps the
    /// authored list and merely stops rendering at the shorter duration.
    pub fn rebase_crop_keys(&mut self, removed: Seconds, duration: Seconds) {
        if removed == Seconds::from_integer(0) {
            return;
        }
        for effect in &mut self.effects {
            if matches!(effect, Effect::Crop { keys, .. } if keys.is_empty()) {
                continue;
            }
            let Some(value) = effect.crop_window_at(removed, duration) else {
                continue;
            };
            let value = clamp_crop_window(value);
            let Effect::Crop { keys, .. } = effect else {
                continue;
            };
            keys.retain(|key| key.at > removed);
            for key in keys.iter_mut() {
                key.at -= removed;
            }
            keys.push(CropKey {
                at: Seconds::from_integer(0),
                x: value.x,
                y: value.y,
                w: value.w,
                h: value.h,
            });
            keys.sort_by_key(|key| key.at);
        }
    }

    /// The left half of a cut at clip-relative `cut`: same id and effects,
    /// source span `[asset_in, source_at(cut))`. The key list is left
    /// untouched; `crop_passes` interpolates each pass over its authored
    /// `start..end` and only renders up to the shorter clip duration, so the
    /// left half is frame-identical to the un-cut clip for every pre-cut
    /// frame — including half-integer authored x/y, because the expressions
    /// are identical rather than sampled into new keys.
    pub(crate) fn split_left_at(&self, cut: Seconds) -> Clip {
        Clip {
            asset_out: self.source_at(cut),
            ..self.clone()
        }
    }

    /// The right half of a cut at clip-relative `cut`: same id and effects,
    /// source span `[source_at(cut), asset_out)`, crop re-based onto the cut.
    /// Callers that need a fresh id overwrite it after cloning.
    pub(crate) fn split_right_at(&self, cut: Seconds, duration: Seconds) -> Clip {
        let mut right = Clip {
            asset_in: self.source_at(cut),
            ..self.clone()
        };
        right.rebase_crop_keys(cut, duration);
        right
    }

    /// Scale key offsets after a retime. `ratio` is old duration / new
    /// duration, so material that was at timeline `t` stays at the same
    /// source frame.
    pub fn scale_crop_keys(&mut self, ratio: Seconds) {
        if ratio <= Seconds::from_integer(0) {
            return;
        }
        for effect in &mut self.effects {
            if let Effect::Crop { keys, .. } = effect {
                for key in keys.iter_mut() {
                    key.at *= ratio;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tiny_dyadic_reduces_before_the_guard() {
        // Raw shift -63 is outside the guard, but 1/2048 reduces to a
        // denominator Seconds holds.
        assert_eq!(exact_ratio(1.0 / 2048.0), Some(Seconds::new(1, 2048)));
        // A genuinely too-fine coordinate still takes the f64 fallback.
        assert_eq!(exact_ratio(0.0001), None);
    }
}
