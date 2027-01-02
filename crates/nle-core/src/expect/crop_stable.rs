//! `crop_stable`: the crop window must not jump or resize faster than the
//! payload allows.

use crate::report::FrameSource;
use crate::time::{Seconds, checked_add, checked_sub, format_seconds, secs_f64};
use crate::timeline::{Clip, Effect, checked_crop_passes_at, crop_passes};

use super::source::resolve_clip_at;
use super::{CheckOutcome, Ctx, failed, passed};

/// A contiguous rendered stretch of one leaf clip with one affine root→clip
/// local mapping. Sibling nested windows of the same clip can jump or repeat
/// their source window, so each distinct mapping is checked on its own.
struct CropGroup<'a> {
    clip: &'a Clip,
    sequence: u32,
    delta: Seconds,
    timeline_start: Seconds,
    timeline_end: Seconds,
}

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
    let groups = match crop_groups(ctx) {
        Ok(groups) => groups,
        Err(detail) => {
            out.detail = Some(detail);
            return out;
        }
    };
    for group in &groups {
        match check_crop_group(ctx, group, max_move, hold_size) {
            Ok(()) => {}
            Err((true, detail)) => return failed(out, detail),
            Err((false, detail)) => {
                out.detail = Some(detail);
                return out;
            }
        }
    }
    passed(out)
}

fn crop_groups<'a>(ctx: &Ctx<'a>) -> Result<Vec<CropGroup<'a>>, String> {
    let mut groups: Vec<CropGroup<'a>> = Vec::new();
    for span in &ctx.report.frame_map {
        if span.timeline_end <= ctx.span.0 || span.timeline_start >= ctx.span.1 {
            continue;
        }
        let FrameSource::Clip { clip: id, .. } = &span.source else {
            continue;
        };
        let resolved = resolve_clip_at(
            ctx.project,
            ctx.sequence,
            span.origin.as_ref(),
            *id,
            span.timeline_start,
        )?;
        let sequence = span
            .origin
            .as_ref()
            .map_or(ctx.sequence, |origin| origin.sequence);
        let delta = resolved.delta();
        if let Some(last) = groups.last_mut()
            && last.sequence == sequence
            && last.clip.id == resolved.clip.id
            && last.delta == delta
            && last.timeline_end == span.timeline_start
        {
            last.timeline_end = span.timeline_end;
            continue;
        }
        groups.push(CropGroup {
            clip: resolved.clip,
            sequence,
            delta,
            timeline_start: span.timeline_start,
            timeline_end: span.timeline_end,
        });
    }
    Ok(groups)
}

fn check_crop_group(
    ctx: &Ctx<'_>,
    group: &CropGroup<'_>,
    max_move: f64,
    hold_size: bool,
) -> Result<(), (bool, String)> {
    let clip = group.clip;
    let id = clip.id;
    let mut crops = clip
        .effects
        .iter()
        .filter(|effect| matches!(effect, Effect::Crop { .. }));
    let Some(crop) = crops.next() else {
        return Ok(()); // no crop: nothing to stabilise
    };
    if crops.next().is_some() {
        return Err((true, format!("clip #{id} has multiple crop effects")));
    }
    let root_from = group.timeline_start.max(ctx.span.0);
    let root_to = group.timeline_end.min(ctx.span.1);
    let from = checked_add(&root_from, &group.delta)
        .ok_or_else(|| (false, format!("clip #{id}: clip-local time overflowed")))?;
    let to = checked_add(&root_to, &group.delta)
        .ok_or_else(|| (false, format!("clip #{id}: clip-local time overflowed")))?;
    if from == to {
        return Ok(()); // a point is vacuously stable: no interval to move over
    }
    // Movement comes from the authored pass plan, not raw key times: a pass
    // keeps its authored interpolation range and only stops rendering at
    // `render_end`, so the average rate is the key-pair slope even when the
    // pass is cut by the clip end. A non-linear ease can peak above that
    // average, so multiply by its peak factor before judging. The dense plan's
    // one-frame passes have the same slope but would name a 1/fps window in the
    // detail, so the rate check stays on the sparse plan.
    for pass in crop_passes(crop, clip.duration()) {
        let overlaps = pass.render_start < to && pass.render_end > from;
        if !overlaps {
            continue;
        }
        let span = checked_sub(&pass.end, &pass.start).ok_or_else(|| {
            (
                false,
                format!(
                    "clip #{id} crop pass at {} s has a key span too large to represent",
                    format_seconds(&pass.render_start)
                ),
            )
        })?;
        let dt = secs_f64(&span);
        if dt <= 0.0 {
            return Err((
                true,
                format!(
                    "crop pass is empty at {} s",
                    format_seconds(&pass.render_start)
                ),
            ));
        }
        let peak = pass.ease.peak_rate_factor();
        let dx = (pass.x1 - pass.x0).abs() / dt * peak;
        let dy = (pass.y1 - pass.y0).abs() / dt * peak;
        if dx > max_move || dy > max_move {
            return Err((
                true,
                format!(
                    "clip #{id} crop moves {:.2} %/s over {}..{} s (max {max_move} %/s)",
                    dx.max(dy),
                    format_seconds(&pass.render_start),
                    format_seconds(&pass.render_end)
                ),
            ));
        }
    }
    // A keyed zoom keeps a fixed size per sparse pass; the render plan splits a
    // size change into one-frame passes. Judge those sizes so a zoom cannot
    // pass `hold_size` just because no sparse boundary steps.
    if hold_size {
        let dense =
            checked_crop_passes_at(crop, clip.duration(), ctx.report.fps).ok_or_else(|| {
                (
                    false,
                    format!(
                        "clip #{id} crop pass plan is unrepresentable or has too many dense passes"
                    ),
                )
            })?;
        for pair in dense.windows(2) {
            let at = pair[1].render_start;
            if at <= from || at >= to {
                continue;
            }
            if (pair[1].w - pair[0].w).abs() > 1e-9 || (pair[1].h - pair[0].h).abs() > 1e-9 {
                return Err((
                    true,
                    format!(
                        "clip #{id} crop size changes at {} s (hold_size)",
                        format_seconds(&at)
                    ),
                ));
            }
        }
    }
    Ok(())
}
