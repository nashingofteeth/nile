//! Fit-aware placement for the clip expert's canvas-space crop windows.
//!
//! A planned `Crop` is a canvas-space window, not the output picture. To make
//! that window fill the deliverable the stack adds an `Offset` that centres the
//! cropped picture box and a `Scale` that sizes it to the viewport the
//! sequence fit actually shows:
//!
//! - `cover`: the fit's centred target-aspect viewport of the source canvas;
//! - `stretch`: the full source canvas, non-uniformly, so stretch later maps
//!   the target-aspect window onto the output without distortion.
//!
//! Identity placement/scale effects are omitted, so a centred default crop
//! stays a single `Crop` effect. The derived percentages are rational functions
//! of the crop window; for keyed crops they are sampled on the frame lattice
//! and simplified with a bounded piecewise-linear pass, while the authored
//! `Crop` keys remain the source of truth for audit, provenance and
//! `crop-stable`.

use nle_core::timeline::{
    CropWindow as CropParams, Ease, Effect, OffsetParams, ResolvedEffect, ScaleParams,
};
use nle_core::{Fit, Seconds, frame_to_seconds_nearest, secs_f64};

use crate::crop::CropWindow;
use crate::error::Error;

/// Piecewise-linear tolerance for derived `Offset`/`Scale` keys, in percentage
/// points (about 0.1 source pixels on a 1920-wide frame).
const KEY_TOLERANCE: f64 = 5e-3;
/// Source-pixel margin the placed box keeps around a cover viewport so the
/// fit's resampling kernel never touches transparent canvas at the frame edge.
pub(crate) const COVER_HEADROOM: f64 = 2.0;

/// Build the effect stack that renders authored `crop` at `output_aspect`
/// under `fit`.
pub(crate) fn stack_for_crop(
    width: u32,
    height: u32,
    output_aspect: f64,
    fit: Fit,
    crop: Effect,
    fps: Option<Seconds>,
) -> Result<Vec<Effect>, Error> {
    let static_window = match &crop {
        Effect::Crop { x, y, w, h, .. } => CropParams {
            x: *x,
            y: *y,
            w: *w,
            h: *h,
        },
        _ => return Err(Error::Invalid("reframe stack expected a crop".into())),
    };
    let base = derived(width, height, output_aspect, fit, &static_window);
    let keyed = matches!(&crop, Effect::Crop { keys, .. } if !keys.is_empty());
    let times = if keyed {
        candidate_times(&crop, fps)
    } else {
        vec![Seconds::from_integer(0)]
    };
    let mut offsets = Vec::with_capacity(times.len());
    let mut scales = Vec::with_capacity(times.len());
    for at in &times {
        let ResolvedEffect::Crop(window) = crop.at(*at) else {
            return Err(Error::Invalid("reframe stack expected a crop".into()));
        };
        let (offset, scale) = derived(width, height, output_aspect, fit, &window);
        offsets.push((*at, offset));
        scales.push((*at, scale));
    }
    let offset = derived_effect(offsets, base.0, |base, keys| Effect::Offset {
        x: base.x,
        y: base.y,
        keys,
        origin: Seconds::from_integer(0),
    })?;
    let scale = derived_effect(scales, base.1, |base, keys| Effect::Scale {
        w: base.w,
        h: base.h,
        keys,
        origin: Seconds::from_integer(0),
    })?;
    let mut stack = vec![crop];
    if let Some(effect) = offset {
        stack.push(effect);
    }
    if let Some(effect) = scale {
        stack.push(effect);
    }
    for effect in &stack {
        if let Some(error) = effect.validation_error() {
            return Err(Error::Invalid(format!(
                "the reframe stack is invalid: {error}"
            )));
        }
    }
    Ok(stack)
}

fn candidate_times(crop: &Effect, fps: Option<Seconds>) -> Vec<Seconds> {
    let Effect::Crop { keys, .. } = crop else {
        return vec![Seconds::from_integer(0)];
    };
    let last = keys
        .last()
        .map(|key| key.at)
        .unwrap_or_else(|| Seconds::from_integer(0));
    let mut times = vec![Seconds::from_integer(0)];
    if let Some(fps) = fps {
        let frames = ((secs_f64(&last) * secs_f64(&fps)).ceil() as i64).max(0);
        // Sample at most a few thousand lattice points for very long clips;
        // the derived curve is smooth, so coarser samples still let the
        // tolerance pass place keys within KEY_TOLERANCE across the pan.
        const MAX_FRAME_SAMPLES: i64 = 5_000;
        let stride = ((frames + MAX_FRAME_SAMPLES - 1) / MAX_FRAME_SAMPLES).max(1);
        let mut frame = 0;
        while frame <= frames {
            let at = frame_to_seconds_nearest(frame, fps);
            if at > last {
                break;
            }
            times.push(at);
            frame += stride;
        }
        let floor = (secs_f64(&last) * secs_f64(&fps)).floor() as i64;
        let at = frame_to_seconds_nearest(floor, fps);
        if at <= last {
            times.push(at);
        }
    }
    for key in keys {
        times.push(key.at);
    }
    times.sort_by(|left, right| secs_f64(left).total_cmp(&secs_f64(right)));
    times.dedup();
    times
}

/// Continuous percent of the current content box to travel by `shift` pixels:
/// `Offset` measures from the picture's current position, so the denominator
/// is the room on the side it moves toward. Continuous box edges keep the
/// same percentages exact enough on both the 1x preview and 2x deliverable
/// canvases (integer box rounding differs between them).
fn offset_percent(shift: f64, start: f64, len: f64, full: f64) -> f64 {
    if shift > 0.0 {
        shift * 100.0 / (full - start)
    } else if shift < 0.0 {
        shift * 100.0 / (start + len)
    } else {
        0.0
    }
}

fn derived(
    width: u32,
    height: u32,
    output_aspect: f64,
    fit: Fit,
    window: &CropParams,
) -> (OffsetParams, ScaleParams) {
    let (fbw, fbh) = (f64::from(width), f64::from(height));
    let (bx, by) = (fbw * window.x / 100.0, fbh * window.y / 100.0);
    let (bw, bh) = (fbw * window.w / 100.0, fbh * window.h / 100.0);
    let dx = fbw / 2.0 - (bx + bw / 2.0);
    let dy = fbh / 2.0 - (by + bh / 2.0);
    let offset = OffsetParams {
        x: offset_percent(dx, bx, bw, fbw),
        y: offset_percent(dy, by, bh, fbh),
    };
    let (dw, dh) = match fit {
        Fit::Cover => {
            let viewport = CropWindow::for_aspect(width, height, output_aspect);
            (fbw * viewport.w / 100.0, fbh * viewport.h / 100.0)
        }
        Fit::Stretch | Fit::Contain => (fbw, fbh),
    };
    let full_canvas = (dw - fbw).abs() <= 1e-9 && (dh - fbh).abs() <= 1e-9;
    let covers = if full_canvas {
        bw >= fbw - 1e-9 && bh >= fbh - 1e-9
    } else {
        match fit {
            Fit::Cover => bw >= dw + 2.0 * COVER_HEADROOM && bh >= dh + 2.0 * COVER_HEADROOM,
            Fit::Stretch | Fit::Contain => {
                bw >= fbw + 2.0 * COVER_HEADROOM && bh >= fbh + 2.0 * COVER_HEADROOM
            }
        }
    };
    let scale = if covers {
        ScaleParams { w: 100.0, h: 100.0 }
    } else {
        match fit {
            Fit::Cover => {
                // Cover uniformly with headroom so the fit's resampling kernel
                // never touches transparent canvas at the frame edge.
                let ratio =
                    ((dw + 2.0 * COVER_HEADROOM) / bw).max((dh + 2.0 * COVER_HEADROOM) / bh);
                ScaleParams {
                    w: ratio * 100.0,
                    h: ratio * 100.0,
                }
            }
            Fit::Stretch | Fit::Contain => ScaleParams {
                w: (fbw + 2.0 * COVER_HEADROOM) * 100.0 / bw,
                h: (fbh + 2.0 * COVER_HEADROOM) * 100.0 / bh,
            },
        }
    };
    (offset, scale)
}

trait DerivedParams: Copy {
    fn coords(self) -> [f64; 2];
    fn identity(self) -> bool;
}

impl DerivedParams for OffsetParams {
    fn coords(self) -> [f64; 2] {
        [self.x, self.y]
    }
    fn identity(self) -> bool {
        self.x.abs() <= 1e-9 && self.y.abs() <= 1e-9
    }
}

impl DerivedParams for ScaleParams {
    fn coords(self) -> [f64; 2] {
        [self.w, self.h]
    }
    fn identity(self) -> bool {
        (self.w - 100.0).abs() <= 1e-9 && (self.h - 100.0).abs() <= 1e-9
    }
}

fn derived_effect<P: DerivedParams>(
    points: Vec<(Seconds, P)>,
    base: P,
    build: impl Fn(P, Vec<nle_core::timeline::Keyframe<P>>) -> Effect,
) -> Result<Option<Effect>, Error> {
    let Some(&(first_at, first)) = points.first() else {
        return Ok(None);
    };
    if base.coords().iter().any(|v| !v.is_finite())
        || points
            .iter()
            .any(|(_, p)| p.coords().iter().any(|v| !v.is_finite()))
    {
        return Err(Error::Invalid(
            "the reframe stack has a non-finite parameter".into(),
        ));
    }
    if points
        .iter()
        .all(|(_, p)| within(p.coords(), first.coords()))
    {
        if within(first.coords(), base.coords()) {
            if first.identity() {
                return Ok(None);
            }
            return Ok(Some(build(base, Vec::new())));
        }
        // The authored crop base (used before a negative-origin head) and
        // the key-0 window differ: keep the base fields and a single key so
        // a head extension holds the base placement, then switches at the
        // authored head.
        let keys = vec![nle_core::timeline::Keyframe::new(
            first_at,
            Ease::Linear,
            first,
        )];
        return Ok(Some(build(base, keys)));
    }
    let kept = simplify(&points);
    let keys: Vec<nle_core::timeline::Keyframe<P>> = kept
        .iter()
        .map(|&index| {
            let (at, params) = points[index];
            nle_core::timeline::Keyframe::new(at, Ease::Linear, params)
        })
        .collect();
    Ok(Some(build(base, keys)))
}

fn within(a: [f64; 2], b: [f64; 2]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= KEY_TOLERANCE)
}

/// Douglas-Peucker on the time/parameter curve: keep the smallest set of
/// authored keyframes whose linear interpolation stays within tolerance.
fn simplify<P: DerivedParams>(points: &[(Seconds, P)]) -> Vec<usize> {
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut stack = vec![(0usize, points.len() - 1)];
    while let Some((start, end)) = stack.pop() {
        if end <= start + 1 {
            continue;
        }
        let (t0, p0) = points[start];
        let (t1, p1) = points[end];
        let t0 = secs_f64(&t0);
        let span = secs_f64(&t1) - t0;
        let a = p0.coords();
        let b = p1.coords();
        let mut worst = 0.0_f64;
        let mut worst_index = None;
        for (index, (at, p)) in points.iter().enumerate().take(end).skip(start + 1) {
            let fraction = if span > 0.0 {
                (secs_f64(at) - t0) / span
            } else {
                0.0
            };
            let c = p.coords();
            let error = (0..2)
                .map(|i| (a[i] + (b[i] - a[i]) * fraction - c[i]).abs())
                .fold(0.0, f64::max);
            if error > worst {
                worst = error;
                worst_index = Some(index);
            }
        }
        if worst > KEY_TOLERANCE
            && let Some(index) = worst_index
        {
            keep[index] = true;
            stack.push((start, index));
            stack.push((index, end));
        }
    }
    keep.iter()
        .enumerate()
        .filter_map(|(index, &kept)| kept.then_some(index))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::Fit;
    use nle_core::timeline::{CropKey, CropWindow as KeyCrop};

    fn crop_effect(width: u32, height: u32, keys: Vec<CropKey>) -> Effect {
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

    #[test]
    fn a_panned_cover_window_stays_centered_with_headroom() {
        let (width, height) = (1920, 1080);
        let base = CropWindow::portrait_9x16(width, height);
        let key = |at: i64, x: f64| {
            CropKey::new(
                Seconds::from_integer(at),
                Ease::Linear,
                KeyCrop {
                    x,
                    y: base.y,
                    w: base.w,
                    h: base.h,
                },
            )
        };
        let crop = crop_effect(width, height, vec![key(0, 0.0), key(2, 100.0 - base.w)]);
        let stack = stack_for_crop(
            width,
            height,
            9.0 / 16.0,
            Fit::Cover,
            crop,
            Some(Seconds::from_integer(30)),
        )
        .expect("stack");
        assert_eq!(
            stack
                .iter()
                .map(|effect| match effect {
                    Effect::Crop { .. } => "crop",
                    Effect::Offset { .. } => "offset",
                    Effect::Scale { .. } => "scale",
                    _ => "other",
                })
                .collect::<Vec<_>>(),
            vec!["crop", "offset", "scale"]
        );
        let offset_keys = match &stack[1] {
            Effect::Offset { keys, .. } => keys.len(),
            _ => 0,
        };
        assert!(
            offset_keys < 61,
            "the pan is simplified, not one key per frame: {offset_keys}"
        );
        let viewport = CropWindow::for_aspect(width, height, 9.0 / 16.0);
        let (vx, vw) = (
            f64::from(width) * viewport.x / 100.0,
            f64::from(width) * viewport.w / 100.0,
        );
        for at in [0, 1, 2] {
            let resolved: Vec<Effect> = Effect::resolved_stack(&stack, Seconds::from_integer(at))
                .into_iter()
                .map(|effect| effect.to_effect())
                .collect();
            let (x, y, w, h) = Effect::geometry(&resolved, (width, height)).visible();
            assert!(
                x as f64 <= vx + 0.5 && (x as f64 + w as f64) >= vx + vw - 0.5,
                "at {at}s the placed box {x},{w} covers the centred viewport {vx}..{}",
                vx + vw
            );
            assert_eq!((y, h), (0, f64::from(height) as i64), "full height");
        }
        // One unprefixed key at the clip head is a static pan-free window.
        let crop = crop_effect(width, height, Vec::new());
        let stack = stack_for_crop(
            width,
            height,
            9.0 / 16.0,
            Fit::Cover,
            crop,
            Some(Seconds::from_integer(30)),
        )
        .expect("stack");
        assert_eq!(
            stack.len(),
            2,
            "crop + headroom scale, no offset: {stack:?}"
        );
        assert!(matches!(stack[1], Effect::Scale { .. }));
    }

    #[test]
    fn a_landscape_stretch_reframe_fills_the_whole_canvas() {
        let (width, height) = (180, 320);
        let target = 16.0 / 9.0;
        let base = CropWindow::for_aspect(width, height, target);
        let crop = Effect::Crop {
            x: base.x,
            y: base.y,
            w: base.w,
            h: base.h,
            keys: vec![CropKey::new(
                Seconds::from_integer(0),
                Ease::Linear,
                KeyCrop {
                    x: base.x,
                    y: base.y,
                    w: base.w,
                    h: base.h,
                },
            )],
            origin: Seconds::from_integer(0),
        };
        let stack = stack_for_crop(
            width,
            height,
            target,
            Fit::Stretch,
            crop,
            Some(Seconds::from_integer(30)),
        )
        .expect("stack");
        let resolved: Vec<Effect> = Effect::resolved_stack(&stack, Seconds::from_integer(0))
            .into_iter()
            .map(|effect| effect.to_effect())
            .collect();
        let geometry = Effect::geometry(&resolved, (width, height));
        assert_eq!(geometry.visible(), (0, 0, 180, 320));
    }

    #[test]
    fn head_extended_panned_crop_keeps_base_placement() {
        let (width, height) = (1920, 1080);
        let base = CropWindow::portrait_9x16(width, height);
        let key = |at: i64, x: f64| {
            CropKey::new(
                Seconds::from_integer(at),
                Ease::Linear,
                KeyCrop {
                    x,
                    y: base.y,
                    w: base.w,
                    h: base.h,
                },
            )
        };
        let crop = crop_effect(width, height, vec![key(0, 0.0), key(2, 100.0 - base.w)]);
        let mut stack = stack_for_crop(
            width,
            height,
            9.0 / 16.0,
            Fit::Cover,
            crop,
            Some(Seconds::from_integer(30)),
        )
        .expect("stack");
        // A head extension makes every keyed effect's origin negative: at
        // local 0 the crop holds its static base window, so placement must
        // hold the base placement (not key-0's panned offset).
        let origin = Seconds::new(-1, 4);
        for effect in &mut stack {
            if effect.is_keyed() {
                match effect {
                    Effect::Crop { origin: at, .. }
                    | Effect::Offset { origin: at, .. }
                    | Effect::Scale { origin: at, .. } => *at = origin,
                    _ => {}
                }
            }
        }
        let resolved: Vec<Effect> = Effect::resolved_stack(&stack, Seconds::from_integer(0))
            .into_iter()
            .map(|effect| effect.to_effect())
            .collect();
        let (x, y, w, h) = Effect::geometry(&resolved, (width, height)).visible();
        let viewport = CropWindow::for_aspect(width, height, 9.0 / 16.0);
        let vx = f64::from(width) * viewport.x / 100.0;
        let vw = f64::from(width) * viewport.w / 100.0;
        assert!(
            x as f64 <= vx + 1.0 && (x as f64 + w as f64) >= vx + vw - 1.0,
            "the base placement covers the centered viewport: {x},{w} vs {vx}..{}",
            vx + vw
        );
        assert_eq!((y, h), (0, 1080));
    }

    #[test]
    fn a_long_panned_crop_keeps_derived_params_within_tolerance() {
        let (width, height) = (1920, 1080);
        let base = CropWindow::portrait_9x16(width, height);
        let key = |at: i64, x: f64| {
            CropKey::new(
                Seconds::from_integer(at),
                Ease::Linear,
                KeyCrop {
                    x,
                    y: base.y,
                    w: base.w,
                    h: base.h,
                },
            )
        };
        let crop = crop_effect(width, height, vec![key(0, 0.0), key(7_200, 100.0 - base.w)]);
        let stack = stack_for_crop(
            width,
            height,
            9.0 / 16.0,
            Fit::Cover,
            crop,
            Some(Seconds::from_integer(30)),
        )
        .expect("long pan stack");
        let at = Seconds::from_integer(1_800);
        let ResolvedEffect::Crop(window) = stack[0].at(at) else {
            panic!("crop");
        };
        let expected = derived(width, height, 9.0 / 16.0, Fit::Cover, &window);
        let ResolvedEffect::Offset(offset) = stack[1].at(at) else {
            panic!("offset");
        };
        let ResolvedEffect::Scale(scale) = stack[2].at(at) else {
            panic!("scale");
        };
        assert!(
            (offset.x - expected.0.x).abs() <= 0.02 && (offset.y - expected.0.y).abs() <= 0.02,
            "long-pan offset {} vs expected {}",
            offset.x,
            expected.0.x
        );
        assert!(
            (scale.w - expected.1.w).abs() <= 0.02 && (scale.h - expected.1.h).abs() <= 0.02,
            "long-pan scale {:?} vs expected {:?}",
            scale,
            expected.1
        );
    }

    #[test]
    fn a_full_frame_matching_aspect_keeps_only_the_crop() {
        let (width, height) = (1080, 1920);
        let base = CropWindow::for_aspect(width, height, 9.0 / 16.0);
        let crop = Effect::Crop {
            x: base.x,
            y: base.y,
            w: base.w,
            h: base.h,
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        };
        let stack = stack_for_crop(
            width,
            height,
            9.0 / 16.0,
            Fit::Cover,
            crop,
            Some(Seconds::from_integer(30)),
        )
        .expect("stack");
        assert_eq!(stack.len(), 1, "identity placement omitted: {stack:?}");
    }
}
