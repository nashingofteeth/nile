//! `work_in_frame`: the picture a clip leaves on the canvas must keep the
//! payload's margin on every side.

use crate::project::{Fit, VideoSettings};
use crate::timeline::{Effect, clamp_crop_window, crop_passes, window_pixels};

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
    match fit {
        // These leave the source map intact (contain letterboxes, showing all).
        Fit::Stretch | Fit::Contain => {}
        // The gate judges the effect chain on the source frame; `cover` scales
        // and crops that frame afterwards. A later slice models it.
        Fit::Cover => {
            out.detail =
                Some("sequence fit cover is not modeled in the CV source mapping".to_string());
            return out;
        }
    }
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
            // samples each pass's ends: x/y are linear inside a pass and
            // w/h are constant, so a margin extreme is always at an end — no
            // per-frame walk.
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
            // window (`window_pixels`), not the authored float: `crop=pw:ph`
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
                let (pw, ph, _, _) = window_pixels(source, window.x, window.y, window.w, window.h);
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
        // Static geometry is exact integer pixels under stretch/contain; the
        // one-pixel slack is only for the keyed branch's fractional x/y.
        let (tol_x, tol_y) = (0.0, 0.0);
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

/// Map a source-pixel box onto the canvas the render produced.
///
/// `stretch` maps the source box straight across; `contain` scales the whole
/// source into the canvas and pads it, so the delivered box includes the
/// letterbox. `cover` never reaches here yet (the gate refuses it). A fit that
/// needs the canvas without one returns `None` so the caller can answer
/// "re-export" instead of guessing.
fn canvas_box(
    fit: Fit,
    canvas: Option<&VideoSettings>,
    source: (u32, u32),
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) -> Option<CanvasBox> {
    let (sw, sh) = (f64::from(source.0), f64::from(source.1));
    match fit {
        Fit::Stretch => Some(CanvasBox {
            left: x * 100.0 / sw,
            top: y * 100.0 / sh,
            right: (x + w) * 100.0 / sw,
            bottom: (y + h) * 100.0 / sh,
            // One source pixel is 1/sw of the canvas width under stretch.
            tol_x: 100.0 / sw,
            tol_y: 100.0 / sh,
        }),
        Fit::Contain => {
            let canvas = canvas?;
            let (cw, ch) = (f64::from(canvas.width), f64::from(canvas.height));
            let scale = (cw / sw).min(ch / sh);
            let ox = (cw - sw * scale) / 2.0;
            let oy = (ch - sh * scale) / 2.0;
            Some(CanvasBox {
                left: (ox + x * scale) * 100.0 / cw,
                top: (oy + y * scale) * 100.0 / ch,
                right: (ox + (x + w) * scale) * 100.0 / cw,
                bottom: (oy + (y + h) * scale) * 100.0 / ch,
                // The source pixel is scaled, then measured on the canvas.
                tol_x: scale * 100.0 / cw,
                tol_y: scale * 100.0 / ch,
            })
        }
        Fit::Cover => unreachable!("cover returns before the run loop"),
    }
}
