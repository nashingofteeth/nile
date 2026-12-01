//! `crop_stable`: the crop window must not jump or resize faster than the
//! payload allows.

use crate::time::{format_seconds, secs_f64};
use crate::timeline::{CropPass, Effect, crop_passes};

use super::run::{RunId, clip_start, run_window, runs};
use super::{CheckOutcome, Ctx, failed, passed};

pub(super) fn check_crop_stable(
    ctx: &Ctx<'_>,
    mut out: CheckOutcome,
    max_move: f64,
    hold_size: bool,
) -> CheckOutcome {
    let Some(sequence) = ctx.project.sequence(ctx.sequence) else {
        out.detail = Some(format!("sequence #{} not found", ctx.sequence));
        return out;
    };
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
        let Some(crop) = clip
            .effects
            .iter()
            .find(|effect| matches!(effect, Effect::Crop { .. }))
        else {
            continue; // no crop: nothing to stabilise
        };
        let Some((from, to)) = run_window(&run, ctx.span, start) else {
            continue;
        };
        if from == to {
            continue; // a point is vacuously stable: no interval to move over
        }
        // Movement comes from the rendered pass plan, not raw key times: a
        // pass keeps its authored interpolation range and only stops rendering
        // at `render_end`, so the average rate is the key-pair slope even when
        // the pass is cut by the clip end. A non-linear ease can peak above
        // that average, so multiply by its peak factor before judging.
        let mut previous: Option<CropPass> = None;
        for pass in crop_passes(crop, clip.duration()) {
            // Only passes that render inside the checked window matter; a
            // move entirely outside the anchor is somebody else's check.
            let overlaps = pass.render_start < to && pass.render_end > from;
            if overlaps {
                let dt = secs_f64(&(pass.end - pass.start));
                if dt <= 0.0 {
                    return failed(
                        out,
                        format!(
                            "crop pass is empty at {} s",
                            format_seconds(&pass.render_start)
                        ),
                    );
                }
                let peak = pass.ease.peak_rate_factor();
                let dx = (pass.x1 - pass.x0).abs() / dt * peak;
                let dy = (pass.y1 - pass.y0).abs() / dt * peak;
                if dx > max_move || dy > max_move {
                    return failed(
                        out,
                        format!(
                            "clip #{id} crop moves {:.2} %/s over {}..{} s (max {max_move} %/s)",
                            dx.max(dy),
                            format_seconds(&pass.render_start),
                            format_seconds(&pass.render_end)
                        ),
                    );
                }
                // A size step at the pass boundary is inside the anchor only
                // when that boundary itself is; a step before `from` does not
                // move during the checked window.
                if hold_size
                    && pass.render_start > from
                    && pass.render_start < to
                    && let Some(before) = previous
                    && ((pass.w - before.w).abs() > 1e-9 || (pass.h - before.h).abs() > 1e-9)
                {
                    return failed(
                        out,
                        format!(
                            "clip #{id} crop size changes between {} s and {} s (hold_size)",
                            format_seconds(&before.render_start),
                            format_seconds(&pass.render_start)
                        ),
                    );
                }
            }
            previous = Some(pass);
        }
    }
    passed(out)
}
