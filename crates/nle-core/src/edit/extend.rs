//! Extend mode's write side: move one edge past a segment instead of
//! overwriting it. The non-ripple form grows into the neighbour and absorbs
//! it when nothing is left; the ripple form shifts the followers.

use crate::project::Project;
use crate::time::Seconds;
use crate::timeline::{Clip, Gap, MAX_TIMELINE_SECONDS, Segment, Track};

use super::transitions::{Straddle, ensure_blend_fits, shift_blend_side, transition_only_span};
use super::trim::{
    reconcile_boundary_side, ripple_gap_in_on, trim_or_absorb_head, trim_or_absorb_tail,
};
use super::util::{
    checked_source_edge, checked_time_add, checked_time_sub, coalesce_gaps_in_batch, raw_index_at,
    secs_f64, segment_note, snap, stamp, track_at, video_track_index,
};
use super::{Batch, EditError, EditOp, planned};

/// `E` — extend an armed clip's head/tail outward on the first video track,
/// growing the timeline instead of overwriting neighbours.
pub fn extend_edge(
    project: &Project,
    clip_id: u32,
    head: bool,
    playhead: f64,
) -> Result<Batch, EditError> {
    extend_edge_on(
        project,
        video_track_index(project)?,
        clip_id,
        head,
        playhead,
    )
}

/// Lengthen the trailing gap on the first video track to reach the playhead.
pub fn extend_gap_end(project: &Project, playhead: f64) -> Result<Batch, EditError> {
    extend_gap_end_on(project, video_track_index(project)?, playhead)
}

/// Move the gap at `index`'s tail to the playhead on the first video track;
/// `ripple` shifts the followers instead of overwriting them.
pub fn extend_gap_tail(
    project: &Project,
    index: usize,
    playhead: f64,
    ripple: bool,
) -> Result<Batch, EditError> {
    extend_gap_tail_on(
        project,
        video_track_index(project)?,
        index,
        playhead,
        ripple,
    )
}

/// Move the gap at `index`'s head to the playhead on the first video track;
/// `ripple` shifts the followers instead of overwriting them.
pub fn extend_gap_head(
    project: &Project,
    index: usize,
    playhead: f64,
    ripple: bool,
) -> Result<Batch, EditError> {
    extend_gap_head_on(
        project,
        video_track_index(project)?,
        index,
        playhead,
        ripple,
    )
}

/// `e` — extend an armed clip's head/tail outward on the first video track,
/// absorbing the neighbours the span covers.
pub fn absorb_outward(
    project: &Project,
    clip_id: u32,
    head: bool,
    playhead: f64,
) -> Result<Batch, EditError> {
    absorb_outward_on(
        project,
        video_track_index(project)?,
        clip_id,
        head,
        playhead,
    )
}

/// Pasting a gap against an existing gap extends it instead of making a
/// second, adjacent gap segment. Delegates to `extend_gap_tail`, so the
/// ripple flag decides whether followers shift (`P`) or are overwritten
/// (`p`). `None` when no gap ends at the playhead.
pub(super) fn extend_gap_ending_at(
    project: &Project,
    track: usize,
    playhead: f64,
    extra: Seconds,
    ripple: bool,
) -> Result<Option<Batch>, EditError> {
    let ti = track;
    let tr = track_at(project, ti)?;
    // The insert/paste lands on the *snapped* boundary, so the gap that
    // absorbs it is the one ending there: `--at 2.99` (or 3.01) beside a cut
    // at 3.0 extends that gap instead of spawning an adjacent second one.
    let t = snap(project, playhead)?;
    let Some(si) = raw_index_at(tr, secs_f64(&t), false)? else {
        return Ok(None);
    };
    let Some((_, _, _, region_end)) = gap_region(tr, si)? else {
        return Ok(None);
    };
    if region_end != t {
        return Ok(None);
    }
    let end = secs_f64(&t) + secs_f64(&extra);
    extend_gap_tail_on(project, track, si, end, ripple).map(Some)
}

/// The extendable clip `clip_id` on `track`: a text refuses typed (no source
/// to pull from), any other id is `ClipNotFound`.
fn armed_clip(track: &Track, clip_id: u32) -> Result<(usize, Clip), EditError> {
    let si = track
        .clip_or_text_index(clip_id)
        .ok_or(EditError::ClipNotFound(clip_id))?;
    match &track.segments[si] {
        Segment::Clip(c) => Ok((si, c.clone())),
        Segment::Text(_) => Err(EditError::TextExtend),
        Segment::Adjustment(_) => Err(EditError::AdjustmentExtend),
        Segment::Sequence(_) => Err(EditError::NestedExtend),
        Segment::Gap(_) | Segment::Transition(_) => Err(EditError::ClipNotFound(clip_id)),
    }
}

/// Extend a clip edge outward to `t` without touching neighbors —
/// followers reseat structurally, so the timeline grows by the
/// extension. The extension consumes source material: the head reaches
/// earlier into the asset, the tail further past its out-point.
/// Material-gated (`BeforeAsset` / `BeyondAsset`); `t` must lie strictly
/// outward of the edge.
pub fn extend_edge_on(
    project: &Project,
    track: usize,
    clip_id: u32,
    head: bool,
    playhead: f64,
) -> Result<Batch, EditError> {
    let t = snap(project, playhead)?;
    let ti = track;
    let track = track_at(project, ti)?;
    let (si, c) = armed_clip(track, clip_id)?;
    let clip_dur = c
        .checked_duration()
        .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let edge = checked_time_add(
        &track.start_of(si),
        &if head {
            Seconds::from_integer(0)
        } else {
            clip_dur
        },
    )?;
    let after = extended_clip(project, &c, edge, t, head)?;
    let side = if head { "head" } else { "tail" };
    let mut ops = vec![EditOp::Replace {
        track: ti,
        index: si,
        before: Segment::Clip(c),
        after: Segment::Clip(after.clone()),
    }];
    // A ripple extend shifts the blend beside the moved edge: its side follows
    // the clip's new edge, or the clip's material would play twice (once in its
    // own span, once inside the crossfade).
    let neighbour = if head {
        si.checked_sub(1)
    } else {
        Some(si + 1)
    };
    if let Some(ni) = neighbour
        && let Some(Segment::Transition(t)) = track.segments.get(ni)
        && !transition_only_span(track, ni)
    {
        let edge_source = if head {
            after.asset_in
        } else {
            after.asset_out
        };
        // The shifted side takes the same span from a new edge, so the edge
        // can push it past the asset even when the clip itself stays inside.
        // Refuse exactly where the trim path does, instead of letting save's
        // clamp drop the blend (tail) or half-rate its side (head).
        let shifted = shift_blend_side(t, !head, edge_source)?;
        ensure_blend_fits(project, &shifted)?;
        ops.push(EditOp::Replace {
            track: ti,
            index: ni,
            before: Segment::Transition(t.clone()),
            after: Segment::Transition(shifted),
        });
    }
    let batch = Batch {
        ops,
        desc: format!("extend {side} of clip #{clip_id} to {}", stamp(project, &t)),
        ..Batch::default()
    };
    planned(project, ti, batch)
}

/// Lengthen the trailing gap to reach `t` (free — gaps have no source
/// material). Used where the timeline itself grows into empty space.
pub fn extend_gap_end_on(
    project: &Project,
    track: usize,
    playhead: f64,
) -> Result<Batch, EditError> {
    let t = snap(project, playhead)?;
    let ti = track;
    let track = track_at(project, ti)?;
    let last = track
        .segments
        .len()
        .checked_sub(1)
        .ok_or(EditError::NoSegment)?;
    let g = match &track.segments[last] {
        Segment::Gap(g) => g.clone(),
        Segment::Clip(_)
        | Segment::Transition(_)
        | Segment::Text(_)
        | Segment::Adjustment(_)
        | Segment::Sequence(_) => {
            return Err(EditError::NoGap);
        }
    };
    let gap_start = track.start_of(last);
    if t <= gap_start {
        return Err(EditError::NothingToTrim(stamp(project, &t)));
    }
    let batch = coalesce_gaps_in_batch(
        project,
        ti,
        Batch {
            ops: vec![EditOp::Replace {
                track: ti,
                index: last,
                before: Segment::Gap(g),
                after: Segment::Gap(Gap {
                    duration: checked_time_sub(&t, &gap_start)?,
                }),
            }],
            desc: format!("extend gap to {}", stamp(project, &t)),
            ..Batch::default()
        },
    )?;
    planned(project, ti, batch)
}

/// Reconcile a surviving blend whose side now touches the grower after a
/// destructive grow landed on its edge.
struct BoundaryReconcile<'a> {
    track: &'a Track,
    ti: usize,
    index: usize,
    left_side: bool,
    neighbour: &'a Segment,
    other: Option<&'a Segment>,
    replace_index: usize,
    ops: &'a mut Vec<EditOp>,
}

fn push_boundary_reconcile(args: BoundaryReconcile<'_>) -> Result<(), EditError> {
    let BoundaryReconcile {
        track,
        ti,
        index: m,
        left_side,
        neighbour,
        other,
        replace_index,
        ops,
    } = args;
    let before = track.segments[m].clone();
    let Segment::Transition(tr) = &before else {
        unreachable!("boundary is a transition")
    };
    let after = reconcile_boundary_side(tr, left_side, neighbour, other)?;
    if after != *tr {
        ops.push(EditOp::Replace {
            track: ti,
            index: replace_index,
            before,
            after: Segment::Transition(after),
        });
    }
    Ok(())
}

/// Reconcile a gap head that grew exactly onto a surviving blend's edge.
fn reconcile_gap_head_boundary(
    track: &Track,
    ti: usize,
    index: usize,
    neighbour: &Segment,
    ops: &mut Vec<EditOp>,
) -> Result<(), EditError> {
    let other = index.checked_sub(1).and_then(|i| track.segments.get(i));
    push_boundary_reconcile(BoundaryReconcile {
        track,
        ti,
        index,
        left_side: false,
        neighbour,
        other,
        replace_index: index,
        ops,
    })
}

/// The adjacent-gap region containing `index`: `(first, last, start, end)`.
/// Adjacent gaps read as one gap, so every gap-edge op addresses the region.
fn gap_region(
    track: &Track,
    index: usize,
) -> Result<Option<(usize, usize, Seconds, Seconds)>, EditError> {
    if !matches!(track.segments.get(index), Some(Segment::Gap(_))) {
        return Ok(None);
    }
    let mut first = index;
    while first > 0 && matches!(track.segments[first - 1], Segment::Gap(_)) {
        first -= 1;
    }
    let mut last = index;
    while last + 1 < track.segments.len() && matches!(track.segments[last + 1], Segment::Gap(_)) {
        last += 1;
    }
    let start = track.start_of(first);
    let end = checked_time_add(&track.start_of(last), &track.segments[last].duration())?;
    Ok(Some((first, last, start, end)))
}

/// Replace a gap region `[first..=last]` with one gap of `duration`, removing
/// its other fragments descending.
fn resize_gap_region(
    ti: usize,
    first: usize,
    last: usize,
    segs: &[Segment],
    duration: Seconds,
) -> Vec<EditOp> {
    let mut ops = vec![EditOp::Replace {
        track: ti,
        index: first,
        before: segs[first].clone(),
        after: Segment::Gap(Gap { duration }),
    }];
    for k in (first..=last).rev() {
        if k == first {
            break;
        }
        ops.push(EditOp::Remove {
            track: ti,
            index: k,
            segment: segs[k].clone(),
        });
    }
    ops
}

/// Move a gap's tail (right edge) to `playhead`, for ANY gap — not just
/// the trailing one. Adjacent gaps are one region, so any fragment index
/// addresses the whole run.
///
/// Shrinking always just reduces the gap (followers follow the prefix
/// sum). Growing splits by `ripple`: `E` (`ripple`) inserts empty space
/// and shifts the following segments right; `e` (replace) overwrites the
/// covered span — gaps merge away and clips are trimmed or removed, the
/// timeline length staying put. Gaps have no source material, so there is
/// no upper bound.
pub fn extend_gap_tail_on(
    project: &Project,
    track: usize,
    index: usize,
    playhead: f64,
    ripple: bool,
) -> Result<Batch, EditError> {
    let t = snap(project, playhead)?;
    let ti = track;
    let track = track_at(project, ti)?;
    let Some((first, last, gap_start, gap_end)) = gap_region(track, index)? else {
        return Err(EditError::NoGap);
    };
    if t <= gap_start {
        return Err(EditError::NothingToTrim(stamp(project, &t)));
    }

    // Shrinking, or ripple-growth: collapse the region to one gap ending at `t`.
    // Followers (prefix sum) shift on their own.
    if t <= gap_end || ripple {
        let duration = checked_time_sub(&t, &gap_start)?;
        let batch = coalesce_gaps_in_batch(
            project,
            ti,
            Batch {
                ops: resize_gap_region(ti, first, last, &track.segments, duration),
                desc: format!("extend gap to {}", stamp(project, &t)),
                ..Batch::default()
            },
        )?;
        return planned(project, ti, batch);
    }

    // Replace-growth: the gap overwrites everything up to `t`. Split the
    // duration, then remove wholly-covered followers (descending) and the
    // region's other fragments, and reconcile a straddled one — the same
    // shape as absorb_outward, but the grower is a gap with no material bound.
    let gap_after = Segment::Gap(Gap {
        duration: checked_time_sub(&t, &gap_start)?,
    });
    let mut ops = vec![EditOp::Replace {
        track: ti,
        index: first,
        before: track.segments[first].clone(),
        after: gap_after.clone(),
    }];
    let mut absorbed: Vec<String> = Vec::new();
    let mut covered: Vec<usize> = Vec::new();
    let mut straddler: Option<usize> = None;
    let mut boundary: Option<usize> = None;
    let mut acc = gap_end;
    for (k, segment) in track.segments.iter().enumerate().skip(last + 1) {
        let dur = segment.duration();
        let next = checked_time_add(&acc, &dur)?;
        if next <= t {
            covered.push(k);
        } else if acc < t && t < next {
            straddler = Some(k);
            break;
        } else {
            if acc == t && matches!(segment, Segment::Transition(_)) {
                boundary = Some(k);
            }
            break;
        }
        acc = next;
    }
    for k in covered.iter().rev() {
        absorbed.push(segment_note(&track.segments[*k]));
        ops.push(EditOp::Remove {
            track: ti,
            index: *k,
            segment: track.segments[*k].clone(),
        });
    }
    for k in (first..=last).rev() {
        if k == first {
            break;
        }
        ops.push(EditOp::Remove {
            track: ti,
            index: k,
            segment: track.segments[k].clone(),
        });
    }
    if let Some(m) = boundary {
        push_boundary_reconcile(BoundaryReconcile {
            track,
            ti,
            index: m,
            left_side: true,
            neighbour: &gap_after,
            other: track.segments.get(m + 1),
            replace_index: first + 1,
            ops: &mut ops,
        })?;
    }
    if let Some(m) = straddler {
        // All covered followers and extra region fragments sat between
        // `first` and `m`, so it lands right after the gap.
        let seg = track.segments[m].clone();
        trim_or_absorb_head(
            project,
            ti,
            Straddle {
                index: first + 1,
                start: track.start_of(m),
                seg,
            },
            t,
            Some(&gap_after),
            &mut ops,
            &mut absorbed,
        )?;
    }
    let mut desc = format!("extend gap to {}", stamp(project, &t));
    if !absorbed.is_empty() {
        desc += &format!(" (absorbed {})", absorbed.join(", "));
    }
    let batch = coalesce_gaps_in_batch(
        project,
        ti,
        Batch {
            ops,
            desc,
            ..Batch::default()
        },
    )?;
    planned(project, ti, batch)
}

/// Move a gap's HEAD (left edge) leftward to `playhead`, growing it over
/// the preceding segment(s) — the mirror of `extend_gap_tail`. Only
/// leftward growth is meaningful: a gap's start is the prefix sum of what
/// precedes it, so moving it left can only be done by shrinking/removing
/// predecessors (there is nothing to ripple — the prefix is anchored at
/// 0). The gap overwrites them: covered gaps merge, a straddled clip is
/// trimmed at its tail. Adjacent gaps read as one region.
pub fn extend_gap_head_on(
    project: &Project,
    track: usize,
    index: usize,
    playhead: f64,
    ripple: bool,
) -> Result<Batch, EditError> {
    let t = snap(project, playhead)?;
    let ti = track;
    let track = track_at(project, ti)?;
    let Some((first, last, gap_start, gap_end)) = gap_region(track, index)? else {
        return Err(EditError::NoGap);
    };
    if t > gap_start && t < gap_end {
        // Inward trim of the head: ripple. A gap's start is the prefix sum
        // of what precedes it, so it cannot move on its own — the gap just
        // loses `delta` and the followers slide left (never growing the
        // preceding clip).
        return ripple_gap_in_on(project, ti, playhead);
    }
    if t >= gap_start {
        return Err(EditError::NothingToTrim(stamp(project, &t)));
    }
    // Ripple: insert empty space at the gap's head. The gap's start is the
    // prefix sum (anchored), so the inserted space merges into the gap —
    // its duration grows and everything after shifts right; the preceding
    // segment is left untouched. (There is nowhere to shift the prefix to,
    // so a plain "push the predecessors left" is impossible.)
    if ripple {
        let duration = checked_time_sub(&gap_end, &t)?;
        let batch = coalesce_gaps_in_batch(
            project,
            ti,
            Batch {
                ops: resize_gap_region(ti, first, last, &track.segments, duration),
                desc: format!("insert gap at {}", stamp(project, &t)),
                ..Batch::default()
            },
        )?;
        return planned(project, ti, batch);
    }
    let duration = checked_time_sub(&gap_end, &t)?;
    let gap_after = Segment::Gap(Gap { duration });
    // Replace the region (its extra fragments are > `first`, so remove them
    // before the lower-index predecessor removals).
    let mut ops = resize_gap_region(ti, first, last, &track.segments, duration);
    let mut absorbed: Vec<String> = Vec::new();
    let mut covered: Vec<usize> = Vec::new();
    let mut straddler: Option<usize> = None;
    let mut boundary: Option<usize> = None;
    let mut acc = gap_start;
    for k in (0..first).rev() {
        let dur = track.segments[k].duration();
        let ks = checked_time_sub(&acc, &dur)?;
        if ks >= t {
            covered.push(k);
        } else if ks < t && t < acc {
            straddler = Some(k);
            break;
        } else {
            if acc == t && matches!(track.segments[k], Segment::Transition(_)) {
                boundary = Some(k);
            }
            break;
        }
        acc = ks;
    }
    // `covered` is already descending, so removals keep lower indices valid.
    for k in &covered {
        absorbed.push(segment_note(&track.segments[*k]));
        ops.push(EditOp::Remove {
            track: ti,
            index: *k,
            segment: track.segments[*k].clone(),
        });
    }
    if let Some(m) = boundary {
        reconcile_gap_head_boundary(track, ti, m, &gap_after, &mut ops)?;
    }
    if let Some(m) = straddler {
        let seg = track.segments[m].clone();
        trim_or_absorb_tail(
            project,
            ti,
            Straddle {
                index: m,
                start: track.start_of(m),
                seg,
            },
            t,
            Some(&gap_after),
            &mut ops,
            &mut absorbed,
        )?;
    }
    let mut desc = format!("extend gap head to {}", stamp(project, &t));
    if !absorbed.is_empty() {
        desc += &format!(" (absorbed {})", absorbed.join(", "));
    }
    let batch = coalesce_gaps_in_batch(
        project,
        ti,
        Batch {
            ops,
            desc,
            ..Batch::default()
        },
    )?;
    planned(project, ti, batch)
}

/// Extend one clip edge to `t`, consuming source material and rebasing crop
/// keys for a head extension. Shared by ripple (`E`) and overwrite (`e`).
fn extended_clip(
    project: &Project,
    c: &Clip,
    edge: Seconds,
    t: Seconds,
    head: bool,
) -> Result<Clip, EditError> {
    if head {
        if t >= edge {
            return Err(EditError::NothingToTrim(stamp(project, &t)));
        }
        let delta = checked_time_sub(&edge, &t)?;
        let (asset_in, span) = checked_source_edge(c, delta, &c.asset_in, false)?;
        if asset_in < Seconds::from_integer(0) {
            return Err(EditError::BeforeAsset {
                id: c.id,
                needed: stamp(project, &span),
                ain: stamp(project, &c.asset_in),
            });
        }
        let mut after = Clip {
            asset_in,
            ..c.clone()
        };
        after.rebase_crop_keys(-delta)?;
        return Ok(after);
    }
    if t <= edge {
        return Err(EditError::NothingToTrim(stamp(project, &t)));
    }
    let (asset_out, _) = checked_source_edge(c, checked_time_sub(&t, &edge)?, &c.asset_out, true)?;
    let asset = project
        .asset(c.asset)
        .ok_or(EditError::ClipNotFound(c.asset))?;
    if let Some(d) = asset.duration()
        && asset_out > d
    {
        return Err(EditError::BeyondAsset {
            id: c.id,
            out: stamp(project, &asset_out),
            duration: stamp(project, &d),
        });
    }
    Ok(Clip {
        asset_out,
        ..c.clone()
    })
}

struct AbsorbOutward<'a> {
    project: &'a Project,
    ti: usize,
    track: &'a Track,
    si: usize,
    t: Seconds,
    clip_edge: Seconds,
    grower: &'a Segment,
    ops: &'a mut Vec<EditOp>,
    absorbed: &'a mut Vec<String>,
}

fn absorb_outward_head(args: AbsorbOutward<'_>) -> Result<(), EditError> {
    let AbsorbOutward {
        project,
        ti,
        track,
        si,
        t,
        clip_edge: start,
        grower,
        ops,
        absorbed,
    } = args;
    // Covered predecessors, descending (higher indices first so
    // lower ones stay valid), then the straddled one (if any).
    let mut straddler: Option<usize> = None;
    let mut boundary: Option<usize> = None;
    let mut covered: Vec<usize> = Vec::new();
    let mut acc = start;
    for k in (0..si).rev() {
        let dur = track.segments[k].duration();
        let ks = checked_time_sub(&acc, &dur)?;
        if ks >= t {
            covered.push(k);
        } else if ks < t && t < acc {
            straddler = Some(k);
            break;
        } else {
            if acc == t && matches!(track.segments[k], Segment::Transition(_)) {
                boundary = Some(k);
            }
            break;
        }
        acc = ks;
    }
    for k in covered {
        absorbed.push(segment_note(&track.segments[k]));
        ops.push(EditOp::Remove {
            track: ti,
            index: k,
            segment: track.segments[k].clone(),
        });
    }
    if let Some(m) = boundary {
        let other = m.checked_sub(1).and_then(|i| track.segments.get(i));
        push_boundary_reconcile(BoundaryReconcile {
            track,
            ti,
            index: m,
            left_side: false,
            neighbour: grower,
            other,
            replace_index: m,
            ops,
        })?;
    }
    if let Some(m) = straddler {
        trim_or_absorb_tail(
            project,
            ti,
            Straddle {
                index: m,
                start: track.start_of(m),
                seg: track.segments[m].clone(),
            },
            t,
            Some(grower),
            ops,
            absorbed,
        )?;
    }
    Ok(())
}

fn absorb_outward_tail(args: AbsorbOutward<'_>) -> Result<(), EditError> {
    let AbsorbOutward {
        project,
        ti,
        track,
        si,
        t,
        clip_edge: edge,
        grower,
        ops,
        absorbed,
    } = args;
    // Covered followers, descending, then the straddled one (if any).
    // NOTE: after the removals the straddler sits at si+1, so its
    // pre-state content is passed explicitly with the adjusted index.
    let mut straddler: Option<usize> = None;
    let mut boundary: Option<usize> = None;
    let mut covered: Vec<usize> = Vec::new();
    let mut acc = edge;
    for (k, segment) in track.segments.iter().enumerate().skip(si + 1) {
        let dur = segment.duration();
        let next = checked_time_add(&acc, &dur)?;
        if next <= t {
            covered.push(k);
        } else if acc < t && t < next {
            straddler = Some(k);
            break;
        } else {
            if acc == t && matches!(segment, Segment::Transition(_)) {
                boundary = Some(k);
            }
            break;
        }
        acc = next;
    }
    for k in covered.iter().rev() {
        absorbed.push(segment_note(&track.segments[*k]));
        ops.push(EditOp::Remove {
            track: ti,
            index: *k,
            segment: track.segments[*k].clone(),
        });
    }
    if let Some(m) = boundary {
        push_boundary_reconcile(BoundaryReconcile {
            track,
            ti,
            index: m,
            left_side: true,
            neighbour: grower,
            other: track.segments.get(m + 1),
            replace_index: si + 1,
            ops,
        })?;
    }
    if let Some(m) = straddler {
        trim_or_absorb_head(
            project,
            ti,
            Straddle {
                index: si + 1,
                start: track.start_of(m),
                seg: track.segments[m].clone(),
            },
            t,
            Some(grower),
            ops,
            absorbed,
        )?;
    }
    Ok(())
}

/// Extend a clip edge outward past neighboring segments (`e`): everything
/// the span covers is reconciled destructively — gaps and wholly-covered
/// clips are removed, a straddled follower is trimmed at its near edge
/// (absorbed whole when under a frame remains). One batch, one undo.
/// (`E` never reaches here: it pushes everything aside via `extend_edge`.)
pub fn absorb_outward_on(
    project: &Project,
    track: usize,
    clip_id: u32,
    head: bool,
    playhead: f64,
) -> Result<Batch, EditError> {
    let t = snap(project, playhead)?;
    let ti = track;
    let track = track_at(project, ti)?;
    let (si, c) = armed_clip(track, clip_id)?;
    let start = track.start_of(si);
    let clip_dur = c
        .checked_duration()
        .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let edge = checked_time_add(
        &start,
        &if head {
            Seconds::from_integer(0)
        } else {
            clip_dur
        },
    )?;

    // Extend the armed edge first (indices below stay valid throughout).
    let after = extended_clip(project, &c, edge, t, head)?;
    let grower = Segment::Clip(after.clone());
    let mut ops = vec![EditOp::Replace {
        track: ti,
        index: si,
        before: Segment::Clip(c),
        after: Segment::Clip(after),
    }];
    let mut absorbed: Vec<String> = Vec::new();

    if head {
        absorb_outward_head(AbsorbOutward {
            project,
            ti,
            track,
            si,
            t,
            clip_edge: start,
            grower: &grower,
            ops: &mut ops,
            absorbed: &mut absorbed,
        })?;
    } else {
        absorb_outward_tail(AbsorbOutward {
            project,
            ti,
            track,
            si,
            t,
            clip_edge: edge,
            grower: &grower,
            ops: &mut ops,
            absorbed: &mut absorbed,
        })?;
    }

    let side = if head { "head" } else { "tail" };
    let mut desc = format!("extend {side} of clip #{clip_id} to {}", stamp(project, &t));
    if !absorbed.is_empty() {
        desc += &format!(" (absorbed {})", absorbed.join(", "));
    }
    let batch = coalesce_gaps_in_batch(
        project,
        ti,
        Batch {
            ops,
            desc,
            ..Batch::default()
        },
    )?;
    planned(project, ti, batch)
}
