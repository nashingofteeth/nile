//! `work_in_frame`: the picture a clip leaves on the canvas must keep the
//! payload's margin on every side.

use crate::project::{Fit, VideoSettings};
use crate::timeline::{Effect, clamp_crop_window, crop_passes, window_size_pixels};

use super::run::{RunId, clip_start, run_window, runs};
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
        let Some((clip, start)) = clip_start(sequence, id) else {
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
        // A keyed crop renders through its own pass graph, so its window is a
        // percentage of the picture at each key (the exporter's crop window).
        if let Some(crop) = keyed_crop {
            let Some((from, to)) = run_window(&run, ctx.span, start) else {
                continue;
            };
            let passes = crop_passes(crop, clip.duration());
            // A point anchor samples the one frame it names. An interval
            // samples each pass's ends: x/y are monotone inside a pass
            // (linear, or smoothstep on [0,1]) and w/h are constant, so a
            // margin extreme is always at an end — no per-frame walk. A future
            // non-monotone ease must add a per-frame walk.
            let windows = if from == to {
                passes
                    .iter()
                    .rev()
                    .find(|pass| pass.render_start <= from)
                    .map(|pass| vec![clamp_crop_window(pass.window_at(from))])
                    .unwrap_or_default()
            } else {
                let mut windows = Vec::new();
                for pass in &passes {
                    let a = pass.render_start.max(from);
                    let b = pass.render_end.min(to);
                    if b <= a {
                        continue;
                    }
                    windows.push(clamp_crop_window(pass.window_at(a)));
                    windows.push(clamp_crop_window(pass.window_at(b)));
                }
                windows
            };
            // The pass crops and places the window on the source canvas; the
            // render then maps that canvas onto the output with the report's
            // fit. The window's width/height are the rendered even-pixel
            // window (`window_size_pixels`), not the authored float: `crop=pw:ph`
            // rounds them, so judging the authored percentage can be off by a
            // pixel. x/y stay authored/fractional; ffmpeg rounds those per
            // frame and clamps at the edge, hence the one-source-pixel slack
            // applied below.
            let Some(source) = ctx
                .project
                .asset(clip.asset)
                .and_then(|asset| asset.video_size())
            else {
                out.detail = Some(format!(
                    "clip #{id}: a keyed crop needs the asset's frame size"
                ));
                return out;
            };
            let (sw, sh) = (f64::from(source.0), f64::from(source.1));
            for window in windows {
                let (pw, ph) = window_size_pixels(source, window.x, window.y, window.w, window.h);
                let Some(projected) = canvas_box(
                    fit,
                    ctx.report.canvas.as_ref(),
                    source,
                    window.x * sw / 100.0,
                    window.y * sh / 100.0,
                    pw as f64,
                    ph as f64,
                ) else {
                    out.detail = Some(format!("clip #{id}: report carries no canvas; re-export"));
                    return out;
                };
                let Projected::Visible(projected) = projected else {
                    return failed(
                        out,
                        format!("clip #{id} crop leaves no picture on the cover canvas"),
                    );
                };
                if projected.left + projected.tol_x < margin
                    || projected.top + projected.tol_y < margin
                    || projected.right - projected.tol_x > limit
                    || projected.bottom - projected.tol_y > limit
                {
                    return failed(
                        out,
                        format!(
                            "clip #{id} crop leaves the {margin}% margin: x {:.1}, y {:.1}, w {:.1}, h {:.1}",
                            projected.left,
                            projected.top,
                            projected.right - projected.left,
                            projected.bottom - projected.top
                        ),
                    );
                }
            }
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
    /// One source pixel as a horizontal canvas percentage: the slack a check
    /// must allow for the renderer's fractional x/rounding and edge clamp.
    tol_x: f64,
    /// The vertical counterpart of [`CanvasBox::tol_x`].
    tol_y: f64,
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
            // One source pixel is 1/sw of the canvas width under stretch.
            tol_x: 100.0 / sw,
            tol_y: 100.0 / sh,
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
                // The source pixel is scaled, then measured on the canvas.
                tol_x: scale * 100.0 / cw,
                tol_y: scale * 100.0 / ch,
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
                tol_x: scale * 100.0 / cw,
                tol_y: scale * 100.0 / ch,
            }))
        }
    }
}
