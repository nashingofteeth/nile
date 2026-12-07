//! `work_in_frame`: the picture a clip leaves on the canvas must keep the
//! payload's margin on every side. A keyed crop's window is the output
//! picture itself, so it has no constraining box to judge.

use crate::project::{Fit, VideoSettings};
use crate::timeline::Effect;

use super::run::{RunId, clip_start, runs};
use super::{CheckOutcome, Ctx, failed, passed};

pub(super) fn check_work_in_frame(
    ctx: &Ctx<'_>,
    mut out: CheckOutcome,
    margin: f64,
) -> CheckOutcome {
    let Some(sequence) = ctx.project.sequence(ctx.sequence) else {
        out.detail = Some(format!("sequence #{} not found", ctx.sequence));
        return out;
    };
    // The report says what the render fitted; the project may have been
    // hand-edited since. Exhaustive on purpose: a future fit must decide
    // whether the source map still describes the picture left on the canvas.
    let fit = ctx.report.fit;
    // Stretch and contain leave the whole source visible; cover centre-crops
    // it, but the crop is deterministic (scale to fill, cut the overflow), so
    // `canvas_box` can still project the source box onto the delivered picture.
    let limit = 100.0 - margin;
    for run in runs(ctx.report) {
        if !run.overlaps_timeline(ctx.span) {
            continue;
        }
        let RunId::Clip(id) = run.id else {
            continue;
        };
        let Some((clip, _)) = clip_start(sequence, id) else {
            out.detail = Some(format!("clip #{id} is not in sequence #{}", ctx.sequence));
            return out;
        };
        let keyed_crop = clip.effects.iter().find(|effect| effect.is_keyed_crop());
        // A keyed crop is the only effect its pass graph can carry; mixing it
        // with another effect has no single render path to judge (the export's
        // `effect_chain` refuses it, matching `subject-in-frame`).
        if keyed_crop.is_some() && clip.effects.len() > 1 {
            out.detail = Some(format!(
                "clip #{id}: keyed crop shares the clip with another effect"
            ));
            return out;
        }
        // A keyed crop's pass graph scales/pads the crop window directly onto
        // the output: the window *is* the picture, not a box placed on the
        // source canvas. It fills the fitted axis (contain only adds bars),
        // exactly like a clip with no geometry, so the margin rule has nothing
        // to judge. `subject-in-frame` is the window-relative check for pans.
        if keyed_crop.is_some() {
            continue;
        }
        // Static geometry is time-independent: compose the whole chain with
        // the export's own tracker and judge the picture left on the canvas.
        if !clip.effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::Crop { .. } | Effect::Scale { .. } | Effect::Offset { .. }
            )
        }) {
            continue; // no geometry: the whole picture fills the frame
        }
        let Some(source) = ctx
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
        let geometry = Effect::geometry(&clip.effects, source);
        if geometry.is_empty() {
            return failed(out, format!("clip #{id} has no picture left on the canvas"));
        }
        // A no-op scale or a full-window crop leaves the frame untouched and
        // is not a crop to judge.
        if !geometry.changes_picture() {
            continue;
        }
        let (x, y, w, h) = geometry.visible();
        // The geometry tracker works in source pixels; `canvas_box` maps that
        // box through the render's fit, so contain adds the letterbox pad.
        let Some(projected) = canvas_box(
            fit,
            ctx.report.canvas.as_ref(),
            source,
            x as f64,
            y as f64,
            w as f64,
            h as f64,
        ) else {
            out.detail = Some(format!("clip #{id}: report carries no canvas; re-export"));
            return out;
        };
        let Projected::Visible(projected) = projected else {
            return failed(
                out,
                format!("clip #{id} leaves no picture on the cover canvas"),
            );
        };
        // Static geometry is exact integer source pixels under stretch/contain.
        // Only `cover` re-samples it, and its error is the fit's **canvas**
        // rounding — not a source pixel — so this path gets one canvas pixel
        // of slack. The keyed path keeps one source pixel for its fractional
        // x/y.
        let (tol_x, tol_y) = match (fit, ctx.report.canvas.as_ref()) {
            (Fit::Cover, Some(canvas)) => (
                100.0 / f64::from(canvas.width),
                100.0 / f64::from(canvas.height),
            ),
            _ => (0.0, 0.0),
        };
        if projected.left + tol_x < margin
            || projected.top + tol_y < margin
            || projected.right - tol_x > limit
            || projected.bottom - tol_y > limit
        {
            return failed(
                out,
                format!(
                    "clip #{id} picture leaves the {margin}% margin: x {:.1}, y {:.1}, w {:.1}, h {:.1}",
                    projected.left,
                    projected.top,
                    projected.right - projected.left,
                    projected.bottom - projected.top
                ),
            );
        }
    }
    passed(out)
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
