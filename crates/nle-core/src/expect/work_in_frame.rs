//! `work_in_frame`: the picture a clip leaves on the canvas must keep the
//! payload's margin on every side. The clip's effect stack is resolved at each
//! sampled output frame, so a keyed crop pans and resizes in canvas space like
//! every other effect.

use crate::project::{Fit, VideoSettings};
use crate::report::FrameLocation;
use crate::time::Seconds;
use crate::timeline::{Clip, Effect};

use super::geometry::{
    adjustments_have_geometry, geometry_chain_at, geometry_scale, output_geometry_at,
};
use super::source::resolve_clip_at;
use super::{CheckOutcome, Ctx, failed, passed};

pub(super) fn check_work_in_frame(
    ctx: &Ctx<'_>,
    mut out: CheckOutcome,
    margin: f64,
) -> CheckOutcome {
    if ctx.project.sequence(ctx.sequence).is_none() {
        out.detail = Some(format!("sequence #{} not found", ctx.sequence));
        return out;
    }
    // The report says what the render fitted; the project may have been
    // hand-edited since. Exhaustive on purpose: a future fit must decide
    // whether the source map still describes the picture left on the canvas.
    let fit = ctx.report.fit;
    // Stretch and contain leave the whole source visible; cover centre-crops
    // it, but the crop is deterministic (scale to fill, cut the overflow), so
    // `canvas_box` can still project the source box onto the delivered picture.
    let limit = 100.0 - margin;
    // Static geometry is exact integer source pixels under stretch/contain;
    // keyed 2x passes keep half-pixel source precision. Only `cover`
    // re-samples it, and its error is the fit's **canvas** rounding — not
    // a source pixel — so this path gets one canvas pixel of slack.
    let tolerance = canvas_tolerance(fit, ctx.report.canvas.as_ref());
    for frame in ctx.f0..ctx.f1 {
        let Some(location) = ctx.report.locate(frame) else {
            out.detail = Some(format!("no frame map entry covers frame {frame}"));
            return out;
        };
        let clip_at = match frame_clip(ctx, &location) {
            Ok(Some(found)) => found,
            Ok(None) => continue, // a blend/black run has no single clip to judge
            Err(detail) => {
                out.detail = Some(detail);
                return out;
            }
        };
        let (clip, id, at, adjustments) = clip_at;
        if adjustments_have_geometry(&adjustments) {
            match output_frame_box(ctx, id, clip, at, frame, fit, &adjustments) {
                Ok(None) => continue,
                Ok(Some(projected)) => {
                    if let Some(detail) =
                        margin_failure(frame, id, &projected, margin, limit, tolerance)
                    {
                        return failed(out, detail);
                    }
                    continue;
                }
                Err((true, detail)) => return failed(out, detail),
                Err((false, detail)) => {
                    out.detail = Some(detail);
                    return out;
                }
            }
        }
        // Resolve the time-varying stack at this frame. Crop/scale/offset
        // and matte windows compose through the export's own tracker; colour
        // effects leave the geometry alone.
        let Some(chain) = geometry_chain_at(&clip.effects, at) else {
            continue; // no geometry: the whole picture fills the frame
        };
        let Some(source_size) = ctx
            .project
            .asset(clip.asset)
            .and_then(|asset| asset.video_size())
        else {
            out.detail = Some(format!(
                "clip #{id} has geometry effects but asset #{} has no frame size",
                clip.asset
            ));
            return out;
        };
        let scale = geometry_scale(&clip.effects);
        let geometry = crate::timeline::EffectGeometry::scaled(&chain, source_size, scale);
        if geometry.is_empty() {
            return failed(
                out,
                format!("frame {frame}: clip #{id} has no picture left on the canvas"),
            );
        }
        if geometry.has_unmodeled_mask() {
            out.detail = Some(format!(
                "frame {frame}: clip #{id} has an unmodeled matte (image matte or multiple ellipses) whose alpha coverage is unverifiable"
            ));
            return out;
        }
        // A no-op scale or a full-window crop without a matte leaves the frame
        // untouched and is not a crop to judge.
        if !geometry.changes_picture() && !geometry.has_mask() {
            continue;
        }
        let (mut x, mut y, mut w, mut h) = geometry.visible_scaled(scale);
        // A matte clips the visible support to its ellipse bounding box (the
        // ellipse's extremes are visible even with a soft edge).
        if let Some((cx, cy, rx, ry)) = geometry.ellipse_scaled(scale) {
            let left = x.max(cx - rx);
            let top = y.max(cy - ry);
            let right = (x + w).min(cx + rx);
            let bottom = (y + h).min(cy + ry);
            if right <= left || bottom <= top {
                return failed(
                    out,
                    format!("frame {frame}: clip #{id} has no picture left on the canvas"),
                );
            }
            x = left;
            y = top;
            w = right - left;
            h = bottom - top;
        }
        // The geometry tracker works in source pixels; `canvas_box` maps that
        // box through the render's fit, so contain adds the letterbox pad.
        let Some(projected) = canvas_box(fit, ctx.report.canvas.as_ref(), source_size, x, y, w, h)
        else {
            out.detail = Some(format!("clip #{id}: report carries no canvas; re-export"));
            return out;
        };
        let Projected::Visible(projected) = projected else {
            return failed(
                out,
                format!("clip #{id} leaves no picture on the cover canvas"),
            );
        };
        if let Some(detail) = margin_failure(frame, id, &projected, margin, limit, tolerance) {
            return failed(out, detail);
        }
    }
    passed(out)
}

type FrameClip<'a> = (&'a Clip, u32, Seconds, Vec<Vec<Effect>>);

fn frame_clip<'a>(
    ctx: &'a Ctx<'_>,
    location: &FrameLocation,
) -> Result<Option<FrameClip<'a>>, String> {
    let FrameLocation::Clip {
        timeline,
        clip: id,
        origin,
        ..
    } = location
    else {
        return Ok(None);
    };
    let resolved = resolve_clip_at(ctx.project, ctx.sequence, origin.as_ref(), *id, *timeline)?;
    let at = resolved
        .clip_local_at(*timeline)
        .ok_or_else(|| format!("clip #{id}: clip-local time overflowed"))?;
    Ok(Some((resolved.clip, *id, at, resolved.adjustments)))
}

fn canvas_tolerance(fit: Fit, canvas: Option<&VideoSettings>) -> (f64, f64) {
    match (fit, canvas) {
        (Fit::Cover, Some(canvas)) => (
            100.0 / f64::from(canvas.width),
            100.0 / f64::from(canvas.height),
        ),
        _ => (0.0, 0.0),
    }
}

fn margin_failure(
    frame: i64,
    id: u32,
    projected: &CanvasBox,
    margin: f64,
    limit: f64,
    (tol_x, tol_y): (f64, f64),
) -> Option<String> {
    if projected.left + tol_x < margin
        || projected.top + tol_y < margin
        || projected.right - tol_x > limit
        || projected.bottom - tol_y > limit
    {
        Some(format!(
            "frame {frame}: clip #{id} picture leaves the {margin}% margin: x {:.1}, y {:.1}, w {:.1}, h {:.1}",
            projected.left,
            projected.top,
            projected.right - projected.left,
            projected.bottom - projected.top
        ))
    } else {
        None
    }
}

/// Geometry for a frame under active adjustment layers: the clip and fit are
/// tracked on the output canvas, then each adjustment stack applies in export
/// order. Returns the visible box as canvas percentages.
#[allow(clippy::too_many_arguments)]
fn output_frame_box(
    ctx: &Ctx<'_>,
    id: u32,
    clip: &Clip,
    at: Seconds,
    frame: i64,
    fit: Fit,
    adjustments: &[Vec<Effect>],
) -> Result<Option<CanvasBox>, (bool, String)> {
    let Some(source_size) = ctx
        .project
        .asset(clip.asset)
        .and_then(|asset| asset.video_size())
    else {
        return Err((
            false,
            format!(
                "clip #{id} has geometry effects but asset #{} has no frame size",
                clip.asset
            ),
        ));
    };
    let Some(canvas) = ctx.report.canvas.as_ref() else {
        return Err((
            false,
            format!("clip #{id}: report carries no canvas; re-export"),
        ));
    };
    let (cw, ch) = (canvas.width, canvas.height);
    let geometry = output_geometry_at(&clip.effects, at, source_size, fit, (cw, ch), adjustments);
    if geometry.is_empty() {
        return Err((
            true,
            format!("frame {frame}: clip #{id} has no picture left on the canvas"),
        ));
    }
    if geometry.has_unmodeled_mask() {
        return Err((
            false,
            format!(
                "frame {frame}: clip #{id} has an unmodeled matte (image matte or multiple ellipses) whose alpha coverage is unverifiable"
            ),
        ));
    }
    if !geometry.changes_picture() && !geometry.has_mask() {
        return Ok(None);
    }
    let (x, y, w, h) = geometry.visible();
    let (mut x, mut y, mut w, mut h) = (x as f64, y as f64, w as f64, h as f64);
    if let Some((cx, cy, rx, ry)) = geometry.ellipse_scaled(1) {
        let left = x.max(cx - rx);
        let top = y.max(cy - ry);
        let right = (x + w).min(cx + rx);
        let bottom = (y + h).min(cy + ry);
        if right <= left || bottom <= top {
            return Err((
                true,
                format!("frame {frame}: clip #{id} has no picture left on the canvas"),
            ));
        }
        x = left;
        y = top;
        w = right - left;
        h = bottom - top;
    }
    let (cw, ch) = (f64::from(cw), f64::from(ch));
    Ok(Some(CanvasBox {
        left: x * 100.0 / cw,
        top: y * 100.0 / ch,
        right: (x + w) * 100.0 / cw,
        bottom: (y + h) * 100.0 / ch,
    }))
}

/// A source-pixel box as percentages of the canvas the render produced.
struct CanvasBox {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

/// A source box's fate after the sequence fit: visible on the canvas, or
/// entirely cropped away. `cover` is the only fit that can make it empty; the
/// enum keeps "no canvas in the report" (`None` from [`canvas_box`]) distinct
/// from "the fit cut the picture out" so callers give the right answer.
enum Projected {
    Visible(CanvasBox),
    Empty,
}

/// Map a source-pixel box onto the canvas the render produced.
///
/// `stretch` maps the source box straight across; `contain` scales the whole
/// source into the canvas and pads it, so the delivered box includes the
/// letterbox. `cover` scales to fill and centre-crops the overflow, so the
/// delivered box is the source box intersected with `[0, cw] x [0, ch]`; a
/// box wholly in a cropped-away band is [`Projected::Empty`]. A fit that needs
/// the canvas without one returns `None` so the caller can answer "re-export"
/// instead of guessing.
fn canvas_box(
    fit: Fit,
    canvas: Option<&VideoSettings>,
    source: (u32, u32),
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) -> Option<Projected> {
    let (sw, sh) = (f64::from(source.0), f64::from(source.1));
    match fit {
        Fit::Stretch => Some(Projected::Visible(CanvasBox {
            left: x * 100.0 / sw,
            top: y * 100.0 / sh,
            right: (x + w) * 100.0 / sw,
            bottom: (y + h) * 100.0 / sh,
        })),
        Fit::Contain => {
            let canvas = canvas?;
            let (cw, ch) = (f64::from(canvas.width), f64::from(canvas.height));
            let scale = (cw / sw).min(ch / sh);
            let ox = (cw - sw * scale) / 2.0;
            let oy = (ch - sh * scale) / 2.0;
            Some(Projected::Visible(CanvasBox {
                left: (ox + x * scale) * 100.0 / cw,
                top: (oy + y * scale) * 100.0 / ch,
                right: (ox + (x + w) * scale) * 100.0 / cw,
                bottom: (oy + (y + h) * scale) * 100.0 / ch,
            }))
        }
        Fit::Cover => {
            let canvas = canvas?;
            let (cw, ch) = (f64::from(canvas.width), f64::from(canvas.height));
            let scale = (cw / sw).max(ch / sh);
            // The scaled source is centred on the canvas; the negative offset
            // is the hidden band on each side. `fit_chain` renders exactly
            // `scale=...:force_original_aspect_ratio=increase,crop=cw:ch`.
            let ox = (sw * scale - cw) / 2.0;
            let oy = (sh * scale - ch) / 2.0;
            let left = (x * scale - ox).max(0.0);
            let top = (y * scale - oy).max(0.0);
            let right = ((x + w) * scale - ox).min(cw);
            let bottom = ((y + h) * scale - oy).min(ch);
            if right <= left || bottom <= top {
                return Some(Projected::Empty);
            }
            Some(Projected::Visible(CanvasBox {
                left: left * 100.0 / cw,
                top: top * 100.0 / ch,
                right: right * 100.0 / cw,
                bottom: bottom * 100.0 / ch,
            }))
        }
    }
}
