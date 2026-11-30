//! `work_in_frame`: the picture a clip leaves on the canvas must keep the
//! payload's margin on every side.

use crate::project::{Fit, VideoSettings};
use crate::timeline::{Effect, clamp_crop_window, crop_passes};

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
        // and crops that frame afterwards, changing the picture left on the
        // canvas. The fit sits outside `Effect::geometry`, so no verdict.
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
            for window in windows {
                // The pass crops and places the window on the source canvas;
                // the render then maps that canvas onto the output with the
                // report's fit. Stretch keeps the percentage window; contain
                // converts it to source pixels and projects it through the
                // same letterbox pad as a static effect box.
                let (left, top, right, bottom) = match fit {
                    Fit::Stretch => (window.x, window.y, window.x + window.w, window.y + window.h),
                    Fit::Contain => {
                        let Some(source) = ctx
                            .project
                            .asset(clip.asset)
                            .and_then(|asset| asset.video_size())
                        else {
                            out.detail = Some(format!(
                                "clip #{id}: a keyed crop under contain needs the asset's frame size"
                            ));
                            return out;
                        };
                        let (sw, sh) = (f64::from(source.0), f64::from(source.1));
                        let Some(projected) = canvas_box(
                            fit,
                            ctx.report.canvas.as_ref(),
                            source,
                            window.x * sw / 100.0,
                            window.y * sh / 100.0,
                            window.w * sw / 100.0,
                            window.h * sh / 100.0,
                        ) else {
                            out.detail =
                                Some(format!("clip #{id}: report carries no canvas; re-export"));
                            return out;
                        };
                        projected
                    }
                    Fit::Cover => unreachable!("cover returns before the run loop"),
                };
                if left < margin || top < margin || right > limit || bottom > limit {
                    return failed(
                        out,
                        format!(
                            "clip #{id} crop leaves the {margin}% margin: x {left:.1}, y {top:.1}, w {:.1}, h {:.1}",
                            right - left,
                            bottom - top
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
        let Some((left, top, right, bottom)) = canvas_box(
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
        if left < margin || top < margin || right > limit || bottom > limit {
            return failed(
                out,
                format!(
                    "clip #{id} picture leaves the {margin}% margin: x {left:.1}, y {top:.1}, w {:.1}, h {:.1}",
                    right - left,
                    bottom - top
                ),
            );
        }
    }
    passed(out)
}

/// A source-pixel box as `(left, top, right, bottom)` percentages of the
/// canvas the render produced.
///
/// `stretch` maps the source box straight across; `contain` scales the whole
/// source into the canvas and pads it, so the delivered box includes the
/// letterbox. `cover` never reaches here (the gate refuses it), and a
/// `contain` report without a canvas returns `None` so the caller can answer
/// "re-export" instead of guessing.
fn canvas_box(
    fit: Fit,
    canvas: Option<&VideoSettings>,
    source: (u32, u32),
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) -> Option<(f64, f64, f64, f64)> {
    let (sw, sh) = (f64::from(source.0), f64::from(source.1));
    match fit {
        Fit::Stretch => Some((
            x * 100.0 / sw,
            y * 100.0 / sh,
            (x + w) * 100.0 / sw,
            (y + h) * 100.0 / sh,
        )),
        Fit::Contain => {
            let canvas = canvas?;
            let (cw, ch) = (f64::from(canvas.width), f64::from(canvas.height));
            let scale = (cw / sw).min(ch / sh);
            let ox = (cw - sw * scale) / 2.0;
            let oy = (ch - sh * scale) / 2.0;
            Some((
                (ox + x * scale) * 100.0 / cw,
                (oy + y * scale) * 100.0 / ch,
                (ox + (x + w) * scale) * 100.0 / cw,
                (oy + (y + h) * scale) * 100.0 / ch,
            ))
        }
        Fit::Cover => unreachable!("cover returns before the run loop"),
    }
}
