use super::*;

use nle_core::timeline::checked_offset_of_source;

pub(crate) fn plan_extend(
    project: &Project,
    playhead: f64,
    ripple: bool,
    ti: usize,
) -> Result<ExtendPlan, String> {
    let _ = ripple;
    let (armed, edge) = resolve_armed(project, playhead, ti)?;
    plan_for_armed(project, armed, edge, ti)
}

/// Build the plan for a known armed boundary at `edge`. Split from
/// `plan_extend` so extend mode can re-arm to the other side of a shared
/// cut without re-resolving from a playhead.
pub(crate) fn plan_for_armed(
    project: &Project,
    armed: Armed,
    edge: f64,
    ti: usize,
) -> Result<ExtendPlan, String> {
    let track = project
        .timeline
        .track(ti)
        .ok_or_else(|| "empty timeline".to_string())?;

    match armed {
        Armed::Clip { id, head } => {
            let (s, e) = clip_span(project, id, ti).ok_or_else(|| "clip vanished".to_string())?;
            let idx = track
                .clip_index(id)
                .ok_or_else(|| "clip vanished".to_string())?;
            let clip = match track.segments.get(idx) {
                Some(TimelineSegment::Clip(clip)) => clip,
                _ => return Err("clip vanished".to_string()),
            };
            let asset = project
                .asset(clip.asset)
                .ok_or_else(|| format!("asset #{} is missing", clip.asset))?;
            let fields = clip_plan_fields(asset, track, idx, clip, edge, head, s, e)?;
            Ok(ExtendPlan {
                track: ti,
                armed,
                edge_pos: edge,
                lo: fields.lo,
                hi: fields.hi,
                mat: fields.mat,
                preview: fields.preview,
            })
        }
        Armed::GapTail { index } => {
            let Some((start, end)) = gap_region_bounds(track, index) else {
                return Err("gap vanished".to_string());
            };
            Ok(ExtendPlan {
                track: ti,
                armed,
                edge_pos: secs(&end),
                lo: secs(&start),
                hi: None,
                mat: None,
                preview: ExtendPreviewSpec::Black { origin: start },
            })
        }
        Armed::GapHead { index } => {
            let Some((start, end)) = gap_region_bounds(track, index) else {
                return Err("gap vanished".to_string());
            };
            let gap_start = secs(&start);
            // Gaps have no material, so the head reaches back without
            // bound: extending it left inserts empty space (growing the
            // gap), even past time 0. The gap's own end bounds shrinking.
            Ok(ExtendPlan {
                track: ti,
                armed,
                edge_pos: gap_start,
                lo: f64::NEG_INFINITY,
                hi: Some(secs(&end)),
                mat: None,
                preview: ExtendPreviewSpec::Black {
                    origin: Seconds::from_integer(0),
                },
            })
        }
    }
}

/// Adjacent gaps are one gap: return the containing region's exact bounds.
fn gap_region_bounds(track: &Track, index: usize) -> Option<(Seconds, Seconds)> {
    if !matches!(track.segments.get(index), Some(TimelineSegment::Gap(_))) {
        return None;
    }
    let mut first = index;
    while first > 0 && matches!(track.segments[first - 1], TimelineSegment::Gap(_)) {
        first -= 1;
    }
    let mut last = index;
    while last + 1 < track.segments.len()
        && matches!(track.segments[last + 1], TimelineSegment::Gap(_))
    {
        last += 1;
    }
    Some((
        track.start_of(first),
        track.start_of(last) + track.segments[last].duration(),
    ))
}

struct ClipPlanFields {
    lo: f64,
    hi: Option<f64>,
    mat: Option<(f64, f64)>,
    preview: ExtendPreviewSpec,
}

/// The clip-plan bounds/material/exact-preview half of `plan_for_armed`.
/// Source↔timeline crossings use exact rational seconds
/// (`checked_offset_of_source` from source zero), converting to f64 only for
/// the UI bounds.
#[allow(clippy::too_many_arguments)]
fn clip_plan_fields(
    asset: &nle_core::Asset,
    track: &Track,
    idx: usize,
    clip: &nle_core::Clip,
    edge: f64,
    head: bool,
    s: f64,
    e: f64,
) -> Result<ClipPlanFields, String> {
    let zero = Seconds::from_integer(0);
    let (ain, aout, speed) = (clip.asset_in, clip.asset_out, clip.speed);
    if speed <= zero {
        return Err("clip speed must be positive".to_string());
    }
    let timeline_of = |source: &Seconds| -> Result<Seconds, String> {
        checked_offset_of_source(zero, speed, *source)
            .ok_or_else(|| "clip rate or source span is too large".to_string())
    };
    let dur_opt = asset.duration();
    let blend = if blend_edge_source(track, idx, edge, head).is_some() {
        adjacent_blend_dur(track, idx, head).unwrap_or(zero)
    } else {
        zero
    };
    let (lo, hi, mat) = if head {
        let room_raw = timeline_of(&ain)?;
        let reserved = checked_sub(&room_raw, &blend)
            .ok_or_else(|| "blend reservation is too large".to_string())?;
        let room = if reserved > zero { reserved } else { zero };
        let lo = if s <= 0.0 {
            -secs(&room_raw)
        } else {
            (s - secs(&room)).max(0.0)
        };
        let mat = match dur_opt {
            Some(d) => {
                let from_ain =
                    checked_sub(&d, &ain).ok_or_else(|| "asset span is too large".to_string())?;
                let end_off = timeline_of(&from_ain)?;
                Some((s - secs(&room_raw), s + secs(&end_off)))
            }
            None => None,
        };
        (lo, Some(e), mat)
    } else {
        let room = match dur_opt {
            Some(d) => {
                let rem =
                    checked_sub(&d, &aout).ok_or_else(|| "asset span is too large".to_string())?;
                let spanned = timeline_of(&rem)?;
                let room = checked_sub(&spanned, &blend)
                    .ok_or_else(|| "blend reservation is too large".to_string())?;
                Some(if room > zero { secs(&room) } else { 0.0 })
            }
            None => None,
        };
        let hi = Some(room.map_or(e, |r| e + r));
        let mat = match dur_opt {
            Some(d) => {
                let head_off = timeline_of(&aout)?;
                let rem =
                    checked_sub(&d, &aout).ok_or_else(|| "asset span is too large".to_string())?;
                let tail_off = timeline_of(&rem)?;
                Some((e - secs(&head_off), e + secs(&tail_off)))
            }
            None => None,
        };
        (s, hi, mat)
    };
    let preview = clip_preview(asset, track, idx, clip, edge, head)?;
    Ok(ClipPlanFields {
        lo,
        hi,
        mat,
        preview,
    })
}

/// Exact preview parameters for a clip-armed edge. A known-duration asset
/// previews from source 0 (origin is the timeline position of source zero);
/// an unknown-duration asset previews only the clip span, so its origin is
/// the segment's exact timeline start.
fn clip_preview(
    asset: &nle_core::Asset,
    track: &Track,
    idx: usize,
    clip: &nle_core::Clip,
    edge: f64,
    head: bool,
) -> Result<ExtendPreviewSpec, String> {
    let zero = Seconds::from_integer(0);
    let (ain, aout, speed) = (clip.asset_in, clip.asset_out, clip.speed);
    match asset.duration() {
        Some(d) => {
            let src_at_edge =
                blend_edge_source(track, idx, edge, head).unwrap_or(if head { ain } else { aout });
            let span = checked_offset_of_source(zero, speed, src_at_edge)
                .ok_or_else(|| "clip rate or source span is too large".to_string())?;
            let edge_exact = Seconds::approximate_float(edge)
                .ok_or_else(|| "extend edge is not representable".to_string())?;
            let origin = checked_sub(&edge_exact, &span)
                .ok_or_else(|| "preview origin is too large".to_string())?;
            let length = if head { aout } else { d };
            Ok(ExtendPreviewSpec::Clip {
                path: asset.path.clone(),
                src_start: zero,
                length,
                origin,
                speed,
            })
        }
        None => {
            let length = checked_sub(&aout, &ain)
                .ok_or_else(|| "clip source span is too large".to_string())?;
            Ok(ExtendPreviewSpec::Clip {
                path: asset.path.clone(),
                src_start: ain,
                length,
                origin: track.start_of(idx),
                speed,
            })
        }
    }
}

pub(crate) fn extend_state(app: &App) -> Option<ExtendState> {
    match &app.mode {
        Mode::Extend(st) => Some(st.clone()),
        _ => None,
    }
}

pub(crate) fn clamp_extend(st: &ExtendState, t: f64) -> f64 {
    t.clamp(st.lo, st.hi.unwrap_or(f64::INFINITY))
}

/// Clamp `t` into the extend range AND land it on the project's frame
/// grid. The material-end bound is off-grid (it derives from the asset's
/// duration), but the commit ops snap to frames internally — leaving the
/// playhead unsnapped would park it a sub-frame away from the cut the
/// commit actually creates (red indicator, "no clip ends here"). Snapping
/// can step just outside the range, so pull back to the nearest in-range
/// frame.
pub(crate) fn snap_extend_target(fps: Option<&Seconds>, st: &ExtendState, t: f64) -> f64 {
    // No floor at 0: a timeline-start segment can extend left of it
    // (material prepended), so `st.lo` may be negative.
    let clamped = clamp_extend(st, t);
    let Some(fps) = fps else { return clamped };
    let f = secs(fps);
    let mut target = (clamped * f).round() / f;
    if let Some(hi) = st.hi
        && target > hi
    {
        target = (hi * f).floor() / f;
    }
    if target < st.lo {
        target = (st.lo * f).ceil() / f;
    }
    target
}

pub(crate) fn armed_desc(armed: &Armed) -> String {
    match armed {
        Armed::Clip { id, head } => {
            format!("{} of clip #{id}", if *head { "head" } else { "tail" })
        }
        Armed::GapTail { .. } => "gap end".to_string(),
        Armed::GapHead { .. } => "gap start".to_string(),
    }
}

/// The timeline length if the current extend position were committed.
/// Runs the real op on a scratch copy so every route (trim, absorb,
/// ripple, gap) projects honestly; falls back to the current length when
/// the commit would refuse or leave an invalid timeline.
pub(crate) fn projected_total(app: &App, st: &ExtendState) -> f64 {
    let fallback = app.total();
    let Ok(kind) = plan_commit(&app.project, &st.armed, st.edge_pos, app.playhead, st.track) else {
        return fallback;
    };
    if kind == CommitKind::Noop {
        return fallback;
    }
    let Ok(batch) = commit_batch(
        &app.project,
        app.playhead,
        &st.armed,
        kind,
        st.ripple,
        st.track,
    ) else {
        return fallback;
    };
    let mut probe = app.project.clone();
    for op in &batch.ops {
        if op.apply(&mut probe).is_err() || probe.validate().is_err() {
            return fallback;
        }
    }
    secs(&probe.timeline.end())
}

/// Map an armed boundary to the catalog's addressing — extend mode
/// resolved it interactively, and the action resolves it back the same
/// way (gap edges by segment index, clip edges by id).
pub(crate) fn target_of_armed(armed: &Armed) -> (Target, Edge) {
    match armed {
        Armed::Clip { id, head } => (Target::Clip(*id), if *head { Edge::In } else { Edge::Out }),
        Armed::GapHead { index } => (Target::Segment(*index), Edge::In),
        Armed::GapTail { index } => (Target::Segment(*index), Edge::Out),
    }
}
