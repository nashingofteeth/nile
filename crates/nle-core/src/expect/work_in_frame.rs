//! `work_in_frame`: the picture a clip leaves on the canvas must keep the
//! payload's margin on every side.

use crate::project::Fit;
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
    // Exhaustive on purpose: a future fit must decide whether the source map
    // still describes the picture left on the canvas.
    match sequence.fit {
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
                if window.x < margin
                    || window.y < margin
                    || window.x + window.w > limit
                    || window.y + window.h > limit
                {
                    return failed(
                        out,
                        format!(
                            "clip #{id} crop leaves the {margin}% margin: x {:.1}, y {:.1}, w {:.1}, h {:.1}",
                            window.x, window.y, window.w, window.h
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
        // The geometry tracker works in source pixels. Under `contain` the
        // whole source is then scaled into the canvas and padded, so the
        // delivered margin is the pad plus the scaled window, not the source
        // percentage. (`cover` never reaches here.)
        let (sw, sh) = (f64::from(source.0), f64::from(source.1));
        let (left, top, right, bottom) = match sequence.fit {
            Fit::Stretch => (
                x as f64 * 100.0 / sw,
                y as f64 * 100.0 / sh,
                (x + w) as f64 * 100.0 / sw,
                (y + h) as f64 * 100.0 / sh,
            ),
            Fit::Contain => {
                let (cw, ch) = sequence
                    .video
                    .as_ref()
                    .map(|v| (v.width, v.height))
                    .unwrap_or((source.0, source.1));
                let (cw, ch) = (f64::from(cw), f64::from(ch));
                let scale = (cw / sw).min(ch / sh);
                let ox = (cw - sw * scale) / 2.0;
                let oy = (ch - sh * scale) / 2.0;
                (
                    (ox + x as f64 * scale) * 100.0 / cw,
                    (oy + y as f64 * scale) * 100.0 / ch,
                    (ox + (x + w) as f64 * scale) * 100.0 / cw,
                    (oy + (y + h) as f64 * scale) * 100.0 / ch,
                )
            }
            Fit::Cover => unreachable!("cover returns before the run loop"),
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
