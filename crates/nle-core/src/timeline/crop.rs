//! Legacy crop-pass planning: the authored pass plan `crop_stable` and crop
//! diagnostics still read (the exporter resolves `Effect::at` per frame
//! through the general stack compiler and the CV checks use `Effect::geometry`),
//! plus the clip methods that move an effect's origin, cut or retime it.

use super::{Clip, CropKey, CropWindow, Ease, Effect, Keyframe, checked_source_time};
use crate::time::{
    Seconds, checked_add, checked_div, checked_mul, checked_sub, frame_of,
    frame_to_seconds_nearest, secs_f64,
};

impl Effect {
    /// The crop window at clip-relative timeline `at`, sampled from the
    /// legacy [`crop_passes`] authored plan (`crop_stable` and edits read it;
    /// export now resolves `Effect::at` through the general stack). `duration`
    /// only limits which passes are rendered: a key past the clip end is still
    /// an interpolation endpoint, so a pass crossing the end keeps its authored
    /// slope and is merely cut at `render_end`.
    ///
    /// The authored timeline is `at + origin`: a split/trim-in moves
    /// `origin`, never the keys, so both halves sample the same line. Before
    /// the authored head the static window is returned; after the last pass
    /// the final window is held by [`CropPass::window_at`]. A key exactly at
    /// the authored sample returns its own window even at the clip end, where
    /// no rendered pass starts: a split/trim there still knows that key.
    pub fn crop_window_at(&self, at: Seconds, duration: Seconds) -> Option<CropWindow> {
        let Effect::Crop {
            x,
            y,
            w,
            h,
            keys,
            origin,
        } = self
        else {
            return None;
        };
        let authored = checked_add(&at, origin)?;
        // A key exactly at the authored time is the state at that instant. It
        // matters at the clip end: the renderer starts no pass for a key at
        // `duration`, but a split/trim landing there still sees that key.
        if let Some(key) = keys.iter().find(|key| key.at == authored) {
            return Some(CropWindow {
                x: key.x,
                y: key.y,
                w: key.w,
                h: key.h,
            });
        }
        if authored <= Seconds::from_integer(0) {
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
            .find(|pass| pass.render_start <= at)
            .map(|pass| pass.window_at(at))
    }

    /// Move a head-extended keyed effect line onto the visible clip head.
    ///
    /// A head extension moves `origin` negative: the authored line starts
    /// `-origin` after the visible head and the static base holds before it.
    /// Keys cannot be stored at negative offsets, so authoring a key in that
    /// hold anchors the line at the visible head instead: every key shifts by
    /// `-origin` and `origin` becomes zero. Visible key times (`at - origin`)
    /// do not change. Returns false when the line already starts at or after
    /// the head, or any shift would overflow the rational time bound (the
    /// effect is left untouched).
    pub fn rebase_crop_to_head(&mut self) -> bool {
        let shift = match self.origin() {
            o if o < Seconds::from_integer(0) => -o,
            _ => return false,
        };
        let shifted_ok = |keys: &[Keyframe<CropWindow>]| -> Option<Vec<Seconds>> {
            keys.iter()
                .map(|key| checked_add(&key.at, &shift))
                .collect()
        };
        match self {
            Effect::Crop { keys, origin, .. } => rebase_list(keys, origin, shift, shifted_ok),
            Effect::Scale { keys, origin, .. } => {
                let ok = |keys: &[Keyframe<super::ScaleParams>]| -> Option<Vec<Seconds>> {
                    keys.iter()
                        .map(|key| checked_add(&key.at, &shift))
                        .collect()
                };
                rebase_list(keys, origin, shift, ok)
            }
            Effect::Offset { keys, origin, .. } => {
                let ok = |keys: &[Keyframe<super::OffsetParams>]| -> Option<Vec<Seconds>> {
                    keys.iter()
                        .map(|key| checked_add(&key.at, &shift))
                        .collect()
                };
                rebase_list(keys, origin, shift, ok)
            }
            Effect::Matte { keys, origin, .. } => {
                let ok = |keys: &[Keyframe<super::MatteParams>]| -> Option<Vec<Seconds>> {
                    keys.iter()
                        .map(|key| checked_add(&key.at, &shift))
                        .collect()
                };
                rebase_list(keys, origin, shift, ok)
            }
            Effect::ImageMatte { keys, origin, .. } => {
                let ok = |keys: &[Keyframe<super::ImageMatteParams>]| -> Option<Vec<Seconds>> {
                    keys.iter()
                        .map(|key| checked_add(&key.at, &shift))
                        .collect()
                };
                rebase_list(keys, origin, shift, ok)
            }
            Effect::Eq { keys, origin, .. } => {
                let ok = |keys: &[Keyframe<super::EqParams>]| -> Option<Vec<Seconds>> {
                    keys.iter()
                        .map(|key| checked_add(&key.at, &shift))
                        .collect()
                };
                rebase_list(keys, origin, shift, ok)
            }
            Effect::Lut { keys, origin, .. } => {
                let ok = |keys: &[Keyframe<super::LutParams>]| -> Option<Vec<Seconds>> {
                    keys.iter()
                        .map(|key| checked_add(&key.at, &shift))
                        .collect()
                };
                rebase_list(keys, origin, shift, ok)
            }
        }
    }
}

/// Shift every key time by `shift` and zero the origin, but only when the
/// effect is keyed and every shifted time stays representable.
fn rebase_list<P>(
    keys: &mut [Keyframe<P>],
    origin: &mut Seconds,
    shift: Seconds,
    shifted: impl Fn(&[Keyframe<P>]) -> Option<Vec<Seconds>>,
) -> bool {
    let Some(times) = shifted(keys) else {
        return false;
    };
    for (key, at) in keys.iter_mut().zip(times) {
        key.at = at;
    }
    *origin = Seconds::from_integer(0);
    let _ = shift;
    true
}

/// One planned keyed-crop pass. `x`/`y` interpolate from `(x0, y0)` to
/// `(x1, y1)` over the **authored** `[start, end)` while `w`/`h` stay
/// constant: the renderer steps size at a key, it does not interpolate it.
///
/// `start`/`end` are the authored line, not the visible slice; `origin` maps
/// local clip time onto that line (`authored = local + origin`).
/// `render_start`/`render_end` are the local clip-relative window this pass
/// actually renders. A cut keeps the authored key list and only clips these
/// render bounds, so both halves feed the renderer the identical expression.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CropPass {
    /// Inclusive authored start of the interpolation line.
    pub start: Seconds,
    /// Exclusive authored interpolation endpoint. This can be past the clip
    /// end; [`CropPass::window_at`] ramps toward it.
    pub end: Seconds,
    /// Local clip-relative inclusive start this pass renders.
    pub render_start: Seconds,
    /// Local clip-relative exclusive render end.
    pub render_end: Seconds,
    /// Authored time at the clip's local zero.
    pub origin: Seconds,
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
    /// Ease shaping the move into the pass's destination key.
    pub ease: Ease,
}

impl CropPass {
    /// The window at local clip time `at`, clamped to the pass. A caller
    /// sampling a point only needs the pass containing it, but clamping keeps
    /// an out-of-range sample honest instead of extrapolating.
    ///
    /// This is the **raw** plan window: between a key and a differently sized
    /// next key x/y can overhang the canvas.
    pub fn window_at(&self, at: Seconds) -> CropWindow {
        let one = Seconds::from_integer(1);
        let fraction = checked_add(&at, &self.origin)
            .map(|authored| linear_fraction(self.start, self.end, authored))
            .unwrap_or(one);
        CropWindow {
            x: interpolate_eased(self.x0, self.x1, fraction, self.ease),
            y: interpolate_eased(self.y0, self.y1, fraction, self.ease),
            w: self.w,
            h: self.h,
        }
    }
}

/// Apply the pass's ease to an exact-rational `fraction`. Linear keeps the
/// historical exact-rational interpolation (so cut frames stay bit-identical);
/// smoothstep shapes the fraction in `f64`, matching the renderer's cubic
/// `t*t*(3-2t)` expansion.
pub(super) fn interpolate_eased(x0: f64, x1: f64, fraction: Seconds, ease: Ease) -> f64 {
    match ease {
        Ease::Linear => interpolate(x0, x1, fraction),
        Ease::Smoothstep => {
            let t = secs_f64(&fraction);
            let shaped = t * t * (3.0 - 2.0 * t);
            x0 + (x1 - x0) * shaped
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
/// half-integer. Evaluating the product as exact rationals keeps the sampled
/// window exact until the final `secs_f64` conversion, so a CV sample or an
/// authored key action agrees with the rendered line (the reduced pairs fit
/// 53 bits, so that conversion is correctly rounded).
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

/// The legacy keyed-crop pass plan `crop_stable` reads. (The exporter now
/// resolves `Effect::at`/`Effect::resolved_stack` per frame and does not call
/// this planner; sizes still step at keys here while `Effect::at` interpolates
/// them.) Passes carry the **authored** line (`start`/`end`, `x0`/`y0`/`x1`/`y1`,
/// `w`/`h`) and a local `render_start`/`render_end`: a split/trim-in moves
/// `origin` but never rewrites a key, so both halves feed the renderer the
/// identical expression.
///
/// Keys are expected valid: `Effect::validation_error` rejects negatives and
/// non-increasing offsets before a project loads or saves, so this planner
/// debug-asserts that assumption (before sorting) instead of silently
/// dropping the head ramp. Key times are **not** clamped to the visible
/// window: a key at/past the end is the previous pass's interpolation
/// endpoint, rendered only up to the clip end. A first key past the end still
/// defines the head ramp (cut at the end) instead of holding the base.
pub fn crop_passes(effect: &Effect, duration: Seconds) -> Vec<CropPass> {
    crop_passes_checked(effect, duration).unwrap_or_default()
}

/// [`crop_passes`] with checked authored timestamps: `None` when an origin or
/// key makes `origin + duration` or a local bound unrepresentable. Legacy
/// diagnostics drop such a pass list instead of panicking or approximating.
fn crop_passes_checked(effect: &Effect, duration: Seconds) -> Option<Vec<CropPass>> {
    let Effect::Crop {
        x,
        y,
        w,
        h,
        keys,
        origin,
    } = effect
    else {
        return Some(Vec::new());
    };
    let base = CropWindow {
        x: *x,
        y: *y,
        w: *w,
        h: *h,
    };
    let zero = Seconds::from_integer(0);
    if keys.is_empty() {
        return Some(vec![CropPass {
            start: *origin,
            end: checked_add(origin, &duration)?,
            render_start: zero,
            render_end: duration,
            origin: *origin,
            x0: base.x,
            y0: base.y,
            x1: base.x,
            y1: base.y,
            w: base.w,
            h: base.h,
            ease: Ease::Linear,
        }]);
    }
    let keys: Vec<&CropKey> = keys.iter().collect();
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

    let visible_end = checked_add(origin, &duration)?;
    let mut passes = Vec::new();
    // A head extension has no authored line before 0: hold the base until
    // the authored head, then the normal plan starts at local `-origin`.
    if *origin < zero && duration > zero {
        let hold_end = (-*origin).min(duration);
        if hold_end > zero {
            passes.push(CropPass {
                start: *origin,
                end: zero,
                render_start: zero,
                render_end: hold_end,
                origin: *origin,
                x0: base.x,
                y0: base.y,
                x1: base.x,
                y1: base.y,
                w: base.w,
                h: base.h,
                ease: Ease::Linear,
            });
        }
    }
    if visible_end > zero {
        for pass in keyed_passes(base, &keys, visible_end) {
            // `keyed_passes` caps its render end at the authored visible end.
            // Map that onto the local clip; a pass wholly before the head or
            // after the tail disappears.
            let local_start = if pass.start > *origin {
                checked_sub(&pass.start, origin)?
            } else {
                zero
            };
            let render_start = local_start.max(zero);
            let render_end = checked_sub(&pass.render_end, origin)?.min(duration);
            if render_start >= render_end {
                continue;
            }
            passes.push(CropPass {
                start: pass.start,
                end: pass.end,
                render_start,
                render_end,
                origin: *origin,
                x0: pass.x0,
                y0: pass.y0,
                x1: pass.x1,
                y1: pass.y1,
                w: pass.w,
                h: pass.h,
                ease: pass.ease,
            });
        }
    }
    Some(passes)
}

/// Maximum dense one-frame passes the legacy `crop_passes_at` planner will
/// materialise for one size-changing pass. Matches the graph compiler's
/// keyed-pass bound (10,000) so a validated extreme fps returns `None` from
/// the checked planner instead of hanging or OOMing `crop_stable`.
pub(crate) const MAX_DENSE_CROP_PASSES: i64 = 10_000;

/// The **dense** legacy plan at `fps`: a pass whose window size changes is
/// split into one-frame passes. `crop_stable` uses it for rate checks; the
/// exporter now uses the general stack compiler (`Effect::at` per frame).
pub fn crop_passes_at(effect: &Effect, duration: Seconds, fps: Seconds) -> Vec<CropPass> {
    checked_crop_passes_at(effect, duration, fps).unwrap_or_default()
}

/// [`crop_passes_at`] with checked timestamps: `None` when the authored line
/// or a dense pass span is unrepresentable, or the dense plan would exceed
/// `MAX_DENSE_CROP_PASSES` (used by `crop_stable`'s dense checks).
pub fn checked_crop_passes_at(
    effect: &Effect,
    duration: Seconds,
    fps: Seconds,
) -> Option<Vec<CropPass>> {
    let passes = crop_passes_checked(effect, duration)?;
    let Effect::Crop { keys, .. } = effect else {
        return Some(passes);
    };
    let zero = Seconds::from_integer(0);
    if fps <= zero || keys.is_empty() {
        return Some(passes);
    }
    let mut out = Vec::with_capacity(passes.len());
    for pass in passes {
        // A head extension before the authored head holds the base window.
        if pass.start < zero {
            out.push(pass);
            continue;
        }
        // The sparse pass ends on the destination key; the key's size is the
        // endpoint of the size line. The final held pass has no next key.
        let (w1, h1) = keys
            .iter()
            .find(|key| key.at == pass.end)
            .map_or((pass.w, pass.h), |key| (key.w, key.h));
        out.extend(densify_pass(pass, w1, h1, fps)?);
    }
    Some(out)
}

/// Split one sparse pass into per-frame passes when its size changes.
fn densify_pass(pass: CropPass, w1: f64, h1: f64, fps: Seconds) -> Option<Vec<CropPass>> {
    if (w1 - pass.w).abs() < 1e-9 && (h1 - pass.h).abs() < 1e-9 {
        return Some(vec![pass]);
    }
    let span = checked_sub(&pass.end, &pass.start)?;
    if span <= Seconds::from_integer(0) {
        return Some(vec![pass]);
    }
    // Only the pass's rendered window exists on the timeline: a key past the
    // clip end still defines the interpolation slope (`pass.end` can be far
    // in the future), but densifying must stop at `render_end` or a
    // hand-edited huge key spins the legacy dense planner forever.
    let visible_start = checked_add(&pass.origin, &pass.render_start)?.max(pass.start);
    let visible_end = checked_add(&pass.origin, &pass.render_end)?.min(pass.end);
    if visible_end <= visible_start {
        return Some(vec![pass]);
    }
    let start_frame = frame_of(Some(&fps), secs_f64(&visible_start));
    let end_frame = frame_of(Some(&fps), secs_f64(&visible_end));
    let frames = end_frame.checked_sub(start_frame)?;
    if frames < 2 {
        return Some(vec![pass]);
    }
    if frames > MAX_DENSE_CROP_PASSES {
        return None;
    }
    let mut out = Vec::new();
    for frame in start_frame..end_frame {
        // Keep the authored endpoints exact; interior boundaries land on the
        // frame grid.
        let t0 = if frame == start_frame {
            visible_start
        } else {
            frame_to_seconds_nearest(frame, fps)
        };
        let t1 = if frame + 1 == end_frame {
            visible_end
        } else {
            frame_to_seconds_nearest(frame + 1, fps)
        };
        if t1 <= t0 {
            continue;
        }
        let f0 = pass_fraction(pass, t0);
        let f1 = pass_fraction(pass, t1);
        let x0 = interpolate_eased(pass.x0, pass.x1, f0, pass.ease);
        let y0 = interpolate_eased(pass.y0, pass.y1, f0, pass.ease);
        let w0 = interpolate_eased(pass.w, w1, f0, pass.ease);
        let h0 = interpolate_eased(pass.h, h1, f0, pass.ease);
        let x1 = interpolate_eased(pass.x0, pass.x1, f1, pass.ease);
        let y1 = interpolate_eased(pass.y0, pass.y1, f1, pass.ease);
        let render_start = checked_sub(&t0, &pass.origin)?.max(pass.render_start);
        let render_end = checked_sub(&t1, &pass.origin)?.min(pass.render_end);
        if render_start >= render_end {
            continue;
        }
        out.push(CropPass {
            start: t0,
            end: t1,
            render_start,
            render_end,
            origin: pass.origin,
            x0,
            y0,
            x1,
            y1,
            w: w0,
            h: h0,
            ease: Ease::Linear,
        });
    }
    Some(if out.is_empty() { vec![pass] } else { out })
}

/// The authored pass fraction at `at`, clamped to `0..=1`. An unrepresentable
/// span or subtraction falls back to `1` instead of panicking in `Ratio`.
pub(super) fn linear_fraction(start: Seconds, end: Seconds, at: Seconds) -> Seconds {
    let zero = Seconds::from_integer(0);
    let one = Seconds::from_integer(1);
    let Some(span) = checked_sub(&end, &start) else {
        return one;
    };
    if span <= zero {
        return one;
    }
    checked_sub(&at, &start)
        .and_then(|elapsed| checked_div(&elapsed, &span))
        .map(|fraction| fraction.clamp(zero, one))
        .unwrap_or(one)
}

fn pass_fraction(pass: CropPass, at: Seconds) -> Seconds {
    linear_fraction(pass.start, pass.end, at)
}

/// The authored plan over an ordered key slice, capped at `visible_end`.
/// Rendered bounds are authored here (`render_start == start`); [`crop_passes`]
/// maps them onto the local clip. Kept separate so the release-safe
/// negative-start skip can be tested without tripping the debug assertion
/// above.
pub(super) fn keyed_passes(
    base: CropWindow,
    keys: &[&CropKey],
    visible_end: Seconds,
) -> Vec<CropPass> {
    let zero = Seconds::from_integer(0);
    let Some(first) = keys.first() else {
        return vec![CropPass {
            start: zero,
            end: visible_end,
            render_start: zero,
            render_end: visible_end,
            origin: zero,
            x0: base.x,
            y0: base.y,
            x1: base.x,
            y1: base.y,
            w: base.w,
            h: base.h,
            ease: Ease::Linear,
        }];
    };
    let mut passes = Vec::new();
    if first.at > zero {
        // The base ramps toward the first key. A key past the end still
        // defines that ramp; only the rendering stops at the clip end.
        let render_end = first.at.min(visible_end);
        if render_end > zero {
            passes.push(CropPass {
                start: zero,
                end: first.at,
                render_start: zero,
                render_end,
                origin: zero,
                x0: base.x,
                y0: base.y,
                x1: first.x,
                y1: first.y,
                w: base.w,
                h: base.h,
                ease: first.ease,
            });
        }
    }
    for (index, key) in keys.iter().enumerate() {
        // Defence in depth for a corrupt in-memory effect (validation runs at
        // load/save and at the edit boundary): never emit a negative trim.
        if key.at < zero || key.at >= visible_end {
            continue;
        }
        // A key at/past the end terminates this pass's interpolation but
        // never starts one; the renderer cuts it at `render_end`.
        let end = keys
            .get(index + 1)
            .map(|next| next.at)
            .unwrap_or(visible_end);
        if end <= key.at {
            continue;
        }
        let (x1, y1, ease) = keys
            .get(index + 1)
            .map(|next| (next.x, next.y, next.ease))
            .unwrap_or((key.x, key.y, key.ease));
        passes.push(CropPass {
            start: key.at,
            end,
            render_start: key.at,
            render_end: end.min(visible_end),
            origin: zero,
            x0: key.x,
            y0: key.y,
            x1,
            y1,
            w: key.w,
            h: key.h,
            ease,
        });
    }
    passes
}

/// Legacy keyed-crop size quantizer: round `value` down to an even pixel count
/// in `2..=max`, clamped so a crop is never zero, odd, or wider than `max`.
/// The general stack compiler/the CV checks no longer call these legacy
/// helper paths (`Effect::geometry` is the tracker); kept for diagnostics and
/// tests. `max` is the room left from the window's x/y (usually
/// `source - px`), so an even value is also trimmed back to an even bound.
/// Kept private: only [`window_size_pixels`] owns the size relationship.
fn even(value: i64, max: i64) -> i64 {
    let value = value.clamp(2, max.max(2));
    let even = value & !1;
    even.max(2).min(max & !1).max(2)
}

/// The even-floored x/y start of a legacy keyed window on one source axis.
///
/// A source dimension below 2 has no valid even travel (an inverted
/// `clamp(0, dim - 2)` would panic), so the usable range collapses to 0 and the
/// size path reports its 2-pixel minimum. For every normal dimension this is
/// exactly the old `clamp(0, dim - 2) & !1`.
fn even_start(dim: i64, pct: f64) -> i64 {
    let raw = (dim as f64 * pct / 100.0).round() as i64;
    raw.clamp(0, (dim - 2).max(0)) & !1
}

/// The chroma-aligned source-pixel start of a legacy keyed window.
///
/// FFmpeg rounds a fractional `crop` x/y to an integer then aligns it to the
/// chroma plane (an even pixel); the legacy helper reproduces that rounding.
/// The size comes from [`window_size_pixels`]; current CV checks resolve
/// `Effect::geometry` instead.
pub fn window_start_pixels(canvas: (u32, u32), x: f64, y: f64) -> (i64, i64) {
    (
        even_start(canvas.0 as i64, x),
        even_start(canvas.1 as i64, y),
    )
}

/// The legacy keyed-window size on its source canvas: `(width, height)`.
///
/// Width/height are rounded, even-floored, and clamped to the room left from
/// the window's own even-clamped start. The current exporter resolves the
/// general stack and CV checks use `Effect::geometry`; this helper only backs
/// the older authored-plan diagnostics. It is total: any source dimension
/// (even a hand-edited 1-pixel one) yields a positive size instead of a panic.
pub fn window_size_pixels(canvas: (u32, u32), x: f64, y: f64, w: f64, h: f64) -> (i64, i64) {
    let (cw, ch) = (canvas.0 as i64, canvas.1 as i64);
    let px = even_start(cw, x);
    let py = even_start(ch, y);
    let pw = even((cw as f64 * w / 100.0).round() as i64, cw - px);
    let ph = even((ch as f64 * h / 100.0).round() as i64, ch - py);
    (pw, ph)
}

impl Clip {
    /// Move the crop's authored origin after `removed` timeline seconds
    /// disappear from the head (negative grows it). Keys are not rewritten or
    /// sampled: advancing `origin` makes the visible head land on the same
    /// authored line, so a split/trim-in reproduces the un-cut expression for
    /// every surviving frame. Static effects stay static; every keyed effect
    /// on the clip (crop, scale, offset, matte, image matte, eq, lut) has its
    /// origin shifted by the same removed head span, because keyed effect
    /// kinds compose.
    ///
    /// A left cut needs nothing here — it keeps the origin and merely stops
    /// rendering at the shorter duration.
    pub fn rebase_crop_keys(&mut self, removed: Seconds) -> Result<(), crate::edit::EditError> {
        if removed == Seconds::from_integer(0) {
            return Ok(());
        }
        let mut effects = self.effects.clone();
        for effect in &mut effects {
            effect.shift_origin_if_keyed(removed)?;
        }
        self.effects = effects;
        Ok(())
    }

    /// The left half of a cut at clip-relative `cut`: same id and effects,
    /// source span `[asset_in, source_at(cut))`. The key list and origin are
    /// untouched; `crop_passes` interpolates each pass over its authored
    /// `start..end` and only renders up to the shorter clip duration, so the
    /// left half is frame-identical to the un-cut clip for every pre-cut
    /// frame — including half-integer authored x/y, because the expressions
    /// are identical rather than sampled into new keys.
    pub(crate) fn split_left_at(&self, cut: Seconds) -> Result<Clip, crate::edit::EditError> {
        let asset_out = checked_source_time(self.asset_in, self.speed, cut)
            .ok_or(crate::edit::EditError::TooLong(super::MAX_TIMELINE_SECONDS))?;
        Ok(Clip {
            asset_out,
            ..self.clone()
        })
    }

    /// The right half of a cut at clip-relative `cut`: same id and effects,
    /// source span `[source_at(cut), asset_out)`, crop origin advanced onto
    /// the cut. Callers that need a fresh id overwrite it after cloning.
    pub(crate) fn split_right_at(&self, cut: Seconds) -> Result<Clip, crate::edit::EditError> {
        let mut right = Clip {
            asset_in: checked_source_time(self.asset_in, self.speed, cut)
                .ok_or(crate::edit::EditError::TooLong(super::MAX_TIMELINE_SECONDS))?,
            ..self.clone()
        };
        right.rebase_crop_keys(cut)?;
        Ok(right)
    }

    /// [`split_left_at`] with checked source arithmetic: `None` when the cut's
    /// source span overflows the exact rational instead of panicking in
    /// `Ratio`.
    pub(crate) fn checked_split_left_at(&self, cut: Seconds) -> Option<Clip> {
        let asset_out = checked_source_time(self.asset_in, self.speed, cut)?;
        Some(Clip {
            asset_out,
            ..self.clone()
        })
    }

    /// [`split_right_at`] with checked source arithmetic.
    pub(crate) fn checked_split_right_at(&self, cut: Seconds) -> Option<Clip> {
        let mut right = Clip {
            asset_in: checked_source_time(self.asset_in, self.speed, cut)?,
            ..self.clone()
        };
        right.rebase_crop_keys(cut).ok()?;
        Some(right)
    }

    /// Move key offsets and the origin after a retime, keeping each on the
    /// same **source frame**. `old_in`/`old_speed` describe the clip before
    /// the retime; `self` already carries the new rate and (when a blend
    /// shifted the head) the new `asset_in`. A plain duration ratio is wrong
    /// once `asset_in` moves.
    pub fn retime_crop_keys(
        &mut self,
        old_in: Seconds,
        old_speed: Seconds,
    ) -> Result<(), crate::edit::EditError> {
        let mut effects = self.effects.clone();
        for effect in &mut effects {
            effect.retime_keys(old_in, old_speed, self.asset_in, self.speed)?;
        }
        self.effects = effects;
        Ok(())
    }

    /// Scale key offsets and the origin by a duration ratio. Only correct
    /// when the visible head stays on the same source (`Document`'s retime
    /// uses [`Clip::retime_crop_keys`] when a blend moves it).
    pub fn scale_crop_keys(&mut self, ratio: Seconds) -> Result<(), crate::edit::EditError> {
        let mut effects = self.effects.clone();
        for effect in &mut effects {
            effect.scale_keys(ratio)?;
        }
        self.effects = effects;
        Ok(())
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
