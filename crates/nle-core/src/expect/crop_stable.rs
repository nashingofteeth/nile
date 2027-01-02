//! `crop_stable`: the crop window must not jump or resize faster than the
//! payload allows.

use crate::time::{checked_sub, format_seconds, secs_f64};
use crate::timeline::{Effect, checked_crop_passes_at, crop_passes};

use super::run::{RunId, run_window, runs};
use super::source::resolve_clip_at;
use super::{CheckOutcome, Ctx, failed, passed};

pub(super) fn check_crop_stable(
    ctx: &Ctx<'_>,
    mut out: CheckOutcome,
    max_move: f64,
    hold_size: bool,
) -> CheckOutcome {
    if ctx.project.sequence(ctx.sequence).is_none() {
        out.detail = Some(format!("sequence #{} not found", ctx.sequence));
        return out;
    }
    for run in runs(ctx.report) {
        if !run.overlaps_timeline(ctx.span) {
            continue;
        }
        let RunId::Clip { clip: id, origin } = &run.id else {
            continue;
        };
        let resolved = match resolve_clip_at(
            ctx.project,
            ctx.sequence,
            origin.as_ref(),
            *id,
            run.timeline_start,
        ) {
            Ok(resolved) => resolved,
            Err(detail) => {
                out.detail = Some(detail);
                return out;
            }
        };
        let clip = resolved.clip;
        let Some(local_start) = resolved.clip_local_at(run.timeline_start) else {
            out.detail = Some(format!("clip #{id}: clip-local time overflowed"));
            return out;
        };
        let Some(offset) = checked_sub(&run.timeline_start, &local_start) else {
            out.detail = Some(format!("clip #{id}: clip-local time overflowed"));
            return out;
        };
        let start = offset;
        let mut crops = clip
            .effects
            .iter()
            .filter(|effect| matches!(effect, Effect::Crop { .. }));
        let Some(crop) = crops.next() else {
            continue; // no crop: nothing to stabilise
        };
        if crops.next().is_some() {
            return failed(out, format!("clip #{id} has multiple crop effects"));
        }
        let Some((from, to)) = run_window(&run, ctx.span, start) else {
            continue;
        };
        if from == to {
            continue; // a point is vacuously stable: no interval to move over
        }
        // Movement comes from the authored pass plan, not raw key times: a
        // pass keeps its authored interpolation range and only stops rendering
        // at `render_end`, so the average rate is the key-pair slope even when
        // the pass is cut by the clip end. A non-linear ease can peak above
        // that average, so multiply by its peak factor before judging. The
        // dense plan's one-frame passes have the same slope but would name a
        // 1/fps window in the detail, so the rate check stays on the sparse
        // plan.
        for pass in crop_passes(crop, clip.duration()) {
            // Only passes that render inside the checked window matter; a
            // move entirely outside the anchor is somebody else's check.
            let overlaps = pass.render_start < to && pass.render_end > from;
            if !overlaps {
                continue;
            }
            let Some(span) = checked_sub(&pass.end, &pass.start) else {
                out.detail = Some(format!(
                    "clip #{id} crop pass at {} s has a key span too large to represent",
                    format_seconds(&pass.render_start)
                ));
                return out;
            };
            let dt = secs_f64(&span);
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
        }
        // A keyed zoom keeps a fixed size per sparse pass; the render plan
        // splits a size change into one-frame passes. Judge those sizes so a
        // zoom cannot pass `hold_size` just because no sparse boundary steps.
        if hold_size {
            let Some(dense) = checked_crop_passes_at(crop, clip.duration(), ctx.report.fps) else {
                out.detail = Some(format!(
                    "clip #{id} crop pass plan is unrepresentable or has too many dense passes"
                ));
                return out;
            };
            for pair in dense.windows(2) {
                let at = pair[1].render_start;
                if at <= from || at >= to {
                    continue;
                }
                if (pair[1].w - pair[0].w).abs() > 1e-9 || (pair[1].h - pair[0].h).abs() > 1e-9 {
                    return failed(
                        out,
                        format!(
                            "clip #{id} crop size changes at {} s (hold_size)",
                            format_seconds(&at)
                        ),
                    );
                }
            }
        }
    }
    passed(out)
}
