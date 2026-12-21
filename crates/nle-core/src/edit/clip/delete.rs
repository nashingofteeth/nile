//! Deleting and consuming: remove a segment (with or without ripple — a
//! track is a sequence, so removal ripples). A trim no longer deletes a clip,
//! so the only consume rule left is the segment-kind routing in
//! `trim::target`.

use crate::project::Project;
use crate::time::{Seconds, checked_add, checked_div, checked_sub};
use crate::timeline::{Clip, Gap, MAX_TIMELINE_SECONDS, Segment, Transition, TransitionSource};

use super::super::transitions::transition_only_span;
use super::super::util::{
    merge_note, merge_pair, raw_index_at, replace_with_many, track_at, video_track_index,
};
use super::super::{Batch, EditError, EditOp, RemovedSpan, planned, planned_removal};

/// `dd` — delete under the playhead on the first video track, leaving a gap
/// where a clip was.
pub fn delete_under(project: &Project, playhead: f64) -> Result<Batch, EditError> {
    delete_under_on(project, video_track_index(project)?, playhead)
}

/// `D` — ripple-delete under the playhead on the first video track.
pub fn delete_ripple(project: &Project, playhead: f64) -> Result<Batch, EditError> {
    delete_ripple_on(project, video_track_index(project)?, playhead)
}

/// `D` on a specific clip id on the first video track; followers slide left.
pub fn delete_clip_ripple_by_id(project: &Project, clip_id: u32) -> Result<Batch, EditError> {
    delete_clip_ripple_by_id_on(project, video_track_index(project)?, clip_id)
}

/// Delete the segment at `index` on the first video track; `ripple` removes it
/// and slides followers, otherwise a clip leaves a gap behind.
pub fn delete_segment(project: &Project, index: usize, ripple: bool) -> Result<Batch, EditError> {
    delete_segment_on(project, video_track_index(project)?, index, ripple)
}

/// Delete a clip by id on the first video track, leaving a gap (dd semantics).
pub fn delete_clip_by_id(project: &Project, clip_id: u32) -> Result<Batch, EditError> {
    delete_clip_by_id_on(project, video_track_index(project)?, clip_id)
}

/// `dd` — delete what's under the playhead, leaving a gap where a clip
/// was (the timeline end is preserved); a gap under the playhead is
/// removed (shrinking the timeline); a transition is removed and hands the
/// frames it had trimmed off its neighbours back to them.
pub fn delete_under_on(project: &Project, track: usize, playhead: f64) -> Result<Batch, EditError> {
    // Resolve the target from the *unsnapped* position: `--at 1.99` beside a
    // cut at 2.0 must delete the left clip, not the one the rounding lands on.
    let ti = track;
    let tr = track_at(project, ti)?;
    let si = raw_index_at(tr, playhead, true)?.ok_or(EditError::NoSegment)?;
    let seg = track_at(project, ti)?.segments[si].clone();
    match seg {
        // Removing a transition gives its trimmed spans back to the
        // neighbours (see `delete_transition_on`).
        Segment::Transition(_) => delete_segment_ripple(project, ti, si),
        Segment::Clip(c) => delete_segment_leaving_gap(
            project,
            ti,
            si,
            Segment::Clip(c),
            "delete clip (gap left behind)".to_string(),
        ),
        Segment::Text(t) => delete_segment_leaving_gap(
            project,
            ti,
            si,
            Segment::Text(t),
            "delete text (gap left behind)".to_string(),
        ),
        Segment::Gap(_) if near_transition(project, ti, si)? => {
            // A gap beside a blend is one of its sides: ripple it away and
            // remove the blend, restoring the other side.
            delete_segment_ripple(project, ti, si)
        }
        Segment::Gap(g) => {
            let mut ops = vec![EditOp::Remove {
                track: ti,
                index: si,
                segment: Segment::Gap(g),
            }];
            let mut desc = "delete gap".to_string();
            // The removal joins si-1 and si+1: merge them when seamless.
            let segs = &track_at(project, ti)?.segments;
            if si > 0
                && si + 1 < segs.len()
                && let Some(merged) = merge_pair(&segs[si - 1], &segs[si + 1])
            {
                desc += &format!(" ({})", merge_note(&segs[si - 1], &segs[si + 1]));
                ops.push(EditOp::Replace {
                    track: ti,
                    index: si - 1,
                    before: segs[si - 1].clone(),
                    after: merged,
                });
                ops.push(EditOp::Remove {
                    track: ti,
                    index: si,
                    segment: segs[si + 1].clone(),
                });
            }
            let batch = Batch::new(ops, desc);
            let start = track_at(project, ti)?.start_of(si);
            planned_removal(project, ti, batch, Some(start))
        }
    }
}

/// Delete a clip with `dd` semantics: replace it with a gap, remove any
/// adjacent transition, and restore the other side's borrowed length. With
/// no adjacent transition this is the old gap-with-fusing path.
fn delete_segment_leaving_gap(
    project: &Project,
    ti: usize,
    si: usize,
    segment: Segment,
    mut desc: String,
) -> Result<Batch, EditError> {
    let segs = &track_at(project, ti)?.segments;
    let mut start = si;
    let mut end = si;
    if si > 0 && matches!(segs[si - 1], Segment::Transition(_)) {
        start -= 1;
    }
    if si + 1 < segs.len() && matches!(segs[si + 1], Segment::Transition(_)) {
        end += 1;
    }
    if start == si && end == si {
        let batch = delete_plain_leaving_gap(ti, si, segs, segment, desc);
        return planned(project, ti, batch);
    }

    let old_track = track_at(project, ti)?;
    let before = segs.clone();
    let mut after = before[..start].to_vec();
    let mut suffix = before[end + 1..].to_vec();
    let mut transitions = 0usize;
    let mut removed_start: Option<Seconds> = None;
    // A blend at the timeline edge has no neighbour to absorb its span, so
    // that span joins the gap the deleted clip leaves behind instead of
    // shortening the track.
    let mut edge_span = Seconds::from_integer(0);
    if start < si
        && let Segment::Transition(t) = &before[start]
    {
        transitions += 1;
        if let Some(left) = after.last_mut() {
            if !restore_left(left, t) {
                if let Segment::Gap(gap) = left {
                    gap.duration += t.dur;
                } else {
                    // A stale clip cannot reclaim the blend's borrowed handle,
                    // so the blend span disappears from the timeline here.
                    removed_start.get_or_insert(old_track.start_of(start));
                }
            }
        } else {
            edge_span += t.dur;
        }
    }
    if end > si
        && let Segment::Transition(t) = &before[end]
    {
        transitions += 1;
        if let Some(right) = suffix.first_mut() {
            if !restore_right(right, t) {
                if let Segment::Gap(gap) = right {
                    gap.duration += t.dur;
                } else {
                    removed_start.get_or_insert(old_track.start_of(end));
                }
            }
        } else {
            edge_span += t.dur;
        }
    }

    // The target's visible span becomes a gap. Fold it into neighbouring
    // gaps, including any transition span that had no clip handle.
    let dur = segment.duration() + edge_span;
    if let Some(Segment::Gap(gap)) = after.last_mut() {
        gap.duration += dur;
    } else {
        after.push(Segment::Gap(Gap { duration: dur }));
    }
    if let (Some(Segment::Gap(left)), Some(Segment::Gap(right))) =
        (after.last_mut(), suffix.first())
    {
        left.duration += right.duration;
        suffix.remove(0);
    }
    after.extend(suffix);
    match transitions {
        0 => {}
        1 => desc += " (removed the adjacent transition)",
        n => desc += &format!(" (removed {n} adjacent transitions)"),
    }
    let batch = super::replace_track_batch(ti, &before, after, desc);
    planned_removal(project, ti, batch, removed_start)
}

/// The plain `dd` case with no adjacent transition: swap the clip for its
/// own duration as a gap, folding it into a gap on either side. Kept out of
/// [`delete_clip_leaving_gap`] so the transition-restoring path stays the
/// readable spine.
fn delete_plain_leaving_gap(
    ti: usize,
    si: usize,
    segs: &[Segment],
    segment: Segment,
    mut desc: String,
) -> Batch {
    let dur = segment.duration();
    let mut ops = replace_with_many(ti, si, &segment, vec![Segment::Gap(Gap { duration: dur })]);
    let left_gap = si > 0 && matches!(segs[si - 1], Segment::Gap(_));
    let right_gap = si + 1 < segs.len() && matches!(segs[si + 1], Segment::Gap(_));
    let new_gap = Segment::Gap(Gap { duration: dur });
    match (left_gap, right_gap) {
        (true, true) => {
            let total = segs[si - 1].duration() + new_gap.duration() + segs[si + 1].duration();
            ops.push(EditOp::Replace {
                track: ti,
                index: si - 1,
                before: segs[si - 1].clone(),
                after: Segment::Gap(Gap { duration: total }),
            });
            ops.push(EditOp::Remove {
                track: ti,
                index: si,
                segment: new_gap,
            });
            ops.push(EditOp::Remove {
                track: ti,
                index: si,
                segment: segs[si + 1].clone(),
            });
            desc += " (merged gaps)";
        }
        (true, false) => {
            let total = segs[si - 1].duration() + new_gap.duration();
            ops.push(EditOp::Replace {
                track: ti,
                index: si - 1,
                before: segs[si - 1].clone(),
                after: Segment::Gap(Gap { duration: total }),
            });
            ops.push(EditOp::Remove {
                track: ti,
                index: si,
                segment: new_gap,
            });
            desc += " (merged gaps)";
        }
        (false, true) => {
            let total = new_gap.duration() + segs[si + 1].duration();
            ops.push(EditOp::Replace {
                track: ti,
                index: si,
                before: new_gap,
                after: Segment::Gap(Gap { duration: total }),
            });
            ops.push(EditOp::Remove {
                track: ti,
                index: si + 1,
                segment: segs[si + 1].clone(),
            });
            desc += " (merged gaps)";
        }
        (false, false) => {}
    }
    Batch::new(ops, desc)
}

fn near_transition(project: &Project, ti: usize, si: usize) -> Result<bool, EditError> {
    let segs = &track_at(project, ti)?.segments;
    Ok((si > 0 && matches!(segs[si - 1], Segment::Transition(_)))
        || (si + 1 < segs.len() && matches!(segs[si + 1], Segment::Transition(_))))
}

/// `D` — ripple delete: remove whatever segment is under the playhead.
/// Followers slide left; the timeline shrinks by its duration.
pub fn delete_ripple_on(
    project: &Project,
    track: usize,
    playhead: f64,
) -> Result<Batch, EditError> {
    let ti = track;
    let tr = track_at(project, ti)?;
    let si = raw_index_at(tr, playhead, true)?.ok_or(EditError::NoSegment)?;
    delete_segment_ripple(project, ti, si)
}

/// Ripple-delete clip `clip_id` by id. Extend mode commits at a consumed
/// edge against the armed clip, not whatever the playhead's boundary
/// resolves to.
pub fn delete_clip_ripple_by_id_on(
    project: &Project,
    track: usize,
    clip_id: u32,
) -> Result<Batch, EditError> {
    let ti = track;
    let si = track_at(project, ti)?
        .clip_or_text_index(clip_id)
        .ok_or(EditError::ClipNotFound(clip_id))?;
    delete_segment_ripple(project, ti, si)
}

/// Remove a transition, handing each side's trimmed span back to the
/// neighbour it was taken from — so `x` then `dd` round-trips. A side is only
/// restored when its neighbour still lines up exactly (same asset, contiguous
/// source); a neighbour edited since `x` is left alone and the material that
/// transition held is simply gone (undo is the way back). The neighbours are
/// *not* merged: before `x` they were two segments, and removing it must not
/// fuse them.
pub(super) fn delete_transition_on(
    project: &Project,
    ti: usize,
    si: usize,
    t: Transition,
) -> Result<Batch, EditError> {
    let tr = track_at(project, ti)?;
    let segs = &tr.segments;
    // A transition-only span is a fade that consumed its whole clip; there is
    // no neighbour to hand a handle back to, so `dd` restores the clip side
    // instead of discarding the only copy of the material.
    if transition_only_span(tr, si)
        && let Some(batch) = restore_consumed_clip(project, ti, si, &t)?
    {
        return Ok(batch);
    }
    let mut ops: Vec<EditOp> = Vec::new();
    let mut restored: Vec<&str> = Vec::new();

    // Outgoing side: the transition holds the left neighbour's trimmed tail,
    // so giving it back means extending that clip's out-point.
    if let Some(Segment::Clip(left)) = si.checked_sub(1).and_then(|i| segs.get(i))
        && let TransitionSource::Clip {
            asset,
            src_in,
            src_out,
            ..
        } = &t.a
        && left.asset == *asset
        && left.asset_out == *src_in
    {
        let after = Clip {
            asset_out: *src_out,
            ..left.clone()
        };
        ops.push(EditOp::Replace {
            track: ti,
            index: si - 1,
            before: Segment::Clip(left.clone()),
            after: Segment::Clip(after),
        });
        restored.push("left");
    }

    // Incoming side: the transition holds the right neighbour's trimmed head,
    // so giving it back means moving that clip's in-point earlier.
    if let Some(Segment::Clip(right)) = segs.get(si + 1)
        && let TransitionSource::Clip {
            asset,
            src_in,
            src_out,
            ..
        } = &t.b
        && right.asset == *asset
        && right.asset_in == *src_out
    {
        let after = Clip {
            asset_in: *src_in,
            ..right.clone()
        };
        ops.push(EditOp::Replace {
            track: ti,
            index: si + 1,
            before: Segment::Clip(right.clone()),
            after: Segment::Clip(after),
        });
        restored.push("right");
    }

    let (ops, desc) = fuse_transition_span(ti, si, segs, t, &restored, ops);
    let batch = Batch::new(ops, desc);
    planned(project, ti, batch)
}

/// One gap, never two: a gap neighbour that was NOT restored (the clip
/// holding the handle was deleted) leaves the removed span as a second
/// adjacent gap — the one shape track deletes never produce
/// (`delete_under_on` fuses). The span must not vanish, which would yank the
/// followers: it joins the neighbouring gap(s). Any restored side already
/// covers the whole blend span (both sides overlay it, black included), so
/// fusing only applies when *nothing* was restored — a restored handle beside
/// a gap leaves that gap alone.
fn fuse_transition_span(
    ti: usize,
    si: usize,
    segs: &[Segment],
    t: Transition,
    restored: &[&str],
    mut ops: Vec<EditOp>,
) -> (Vec<EditOp>, String) {
    let dur = t.dur;
    let blend = Segment::Transition(t);
    let plain = restored.is_empty();
    let left_gap = plain && si > 0 && matches!(segs[si - 1], Segment::Gap(_));
    let right_gap = plain && si + 1 < segs.len() && matches!(segs[si + 1], Segment::Gap(_));
    let mut desc = if restored.is_empty() {
        "delete transition".to_string()
    } else {
        format!(
            "delete transition (restored the {} handle)",
            restored.join(" and ")
        )
    };
    match (left_gap, right_gap) {
        (true, true) => {
            let total = segs[si - 1].duration() + dur + segs[si + 1].duration();
            desc += " (merged gaps)";
            ops.extend([
                EditOp::Replace {
                    track: ti,
                    index: si - 1,
                    before: segs[si - 1].clone(),
                    after: Segment::Gap(Gap { duration: total }),
                },
                EditOp::Remove {
                    track: ti,
                    index: si,
                    segment: blend.clone(),
                },
                EditOp::Remove {
                    track: ti,
                    index: si,
                    segment: segs[si + 1].clone(),
                },
            ]);
        }
        _ if left_gap => {
            desc += " (the span joins the gap)";
            ops.extend([
                EditOp::Replace {
                    track: ti,
                    index: si - 1,
                    before: segs[si - 1].clone(),
                    after: Segment::Gap(Gap {
                        duration: segs[si - 1].duration() + dur,
                    }),
                },
                EditOp::Remove {
                    track: ti,
                    index: si,
                    segment: blend.clone(),
                },
            ]);
        }
        _ if right_gap => {
            desc += " (the span joins the gap)";
            ops.extend([
                EditOp::Replace {
                    track: ti,
                    index: si + 1,
                    before: segs[si + 1].clone(),
                    after: Segment::Gap(Gap {
                        duration: segs[si + 1].duration() + dur,
                    }),
                },
                EditOp::Remove {
                    track: ti,
                    index: si,
                    segment: blend.clone(),
                },
            ]);
        }
        // Stale clip sides on both sides: the blend's span is really gone
        // (see the stale-neighbour test), so plain deletion shortens.
        _ => ops.push(EditOp::Remove {
            track: ti,
            index: si,
            segment: blend,
        }),
    }
    (ops, desc)
}

/// Restore the clip side of a transition-only span as a clip: the whole
/// source span, effects and rate (source span / `dur`) come back under its
/// `owner` id (falling back to a fresh id only for an unvalidated ownerless
/// span), and the timeline length is unchanged. One `Replace` op, so undo
/// puts the transition back exactly.
fn restore_consumed_clip(
    project: &Project,
    ti: usize,
    si: usize,
    t: &Transition,
) -> Result<Option<Batch>, EditError> {
    let side = match (&t.a, &t.b) {
        (side @ TransitionSource::Clip { .. }, TransitionSource::Black)
        | (TransitionSource::Black, side @ TransitionSource::Clip { .. }) => side,
        _ => return Ok(None),
    };
    let TransitionSource::Clip {
        asset,
        src_in,
        src_out,
        effects,
        owner,
    } = side
    else {
        return Ok(None);
    };
    let span = checked_sub(src_out, src_in).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let speed = checked_div(&span, &t.dur).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let clip = Clip {
        id: match owner {
            Some(id) => *id,
            None => project.next_clip_id()?,
        },
        asset: *asset,
        asset_in: *src_in,
        asset_out: *src_out,
        speed,
        effects: effects.clone(),
    };
    Ok(Some(Batch {
        ops: vec![EditOp::Replace {
            track: ti,
            index: si,
            before: Segment::Transition(t.clone()),
            after: Segment::Clip(clip),
        }],
        desc: "delete transition (restored the clip it consumed)".to_string(),
        ..Batch::default()
    }))
}

pub(super) fn delete_segment_ripple(
    project: &Project,
    ti: usize,
    si: usize,
) -> Result<Batch, EditError> {
    let seg = track_at(project, ti)?.segments[si].clone();
    // A transition owns the material either side of it: removing one hands
    // that back rather than rippling, so `x` then `dd` round-trips.
    if let Segment::Transition(t) = seg {
        return delete_transition_on(project, ti, si, t);
    }
    if near_transition(project, ti, si)? {
        // The selected segment is a transition side; remove the blend with
        // it and restore the other side's borrowed length.
        return super::delete_range_on(project, ti, si, si, true);
    }
    let mut ops = vec![EditOp::Remove {
        track: ti,
        index: si,
        segment: seg.clone(),
    }];
    let mut desc = match seg {
        Segment::Clip(_) => "ripple delete".to_string(),
        Segment::Text(_) => "delete text (ripple)".to_string(),
        Segment::Gap(_) => "delete gap (ripple)".to_string(),
        Segment::Transition(_) => unreachable!("handled above"),
    };
    // The removal joins si-1 and si+1: merge them when seamless.
    let segs = &track_at(project, ti)?.segments;
    if si > 0
        && si + 1 < segs.len()
        && let Some(merged) = merge_pair(&segs[si - 1], &segs[si + 1])
    {
        desc += &format!(" ({})", merge_note(&segs[si - 1], &segs[si + 1]));
        ops.push(EditOp::Replace {
            track: ti,
            index: si - 1,
            before: segs[si - 1].clone(),
            after: merged,
        });
        ops.push(EditOp::Remove {
            track: ti,
            index: si,
            segment: segs[si + 1].clone(),
        });
    }
    let batch = Batch::new(ops, desc);
    let start = track_at(project, ti)?.start_of(si);
    planned_removal(project, ti, batch, Some(start))
}

/// Delete the segment at `index`: a gap, or a clip when `ripple`, is
/// removed whole with its neighbours merged; a plain clip delete leaves a
/// gap behind (dd semantics); a transition is removed and gives its trimmed
/// spans back to the neighbours.
pub fn delete_segment_on(
    project: &Project,
    track: usize,
    index: usize,
    ripple: bool,
) -> Result<Batch, EditError> {
    let ti = track;
    match track_at(project, ti)?.segments.get(index) {
        Some(Segment::Gap(_)) | Some(Segment::Clip(_)) | Some(Segment::Text(_)) if ripple => {
            delete_segment_ripple(project, ti, index)
        }
        Some(Segment::Clip(c)) => delete_clip_by_id_on(project, ti, c.id),
        Some(Segment::Text(t)) => {
            let t = t.clone();
            delete_segment_leaving_gap(
                project,
                ti,
                index,
                Segment::Text(t.clone()),
                format!("delete text #{} (gap left behind)", t.id),
            )
        }
        Some(Segment::Gap(_)) => delete_segment_ripple(project, ti, index),
        // Removing a transition gives its trimmed spans back to the
        // neighbours (see `delete_transition_on`).
        Some(Segment::Transition(_)) => delete_segment_ripple(project, ti, index),
        None => Err(EditError::SegmentNotFound(index)),
    }
}

/// CLI `remove <id>`: replace the clip with a gap (dd semantics).
pub fn delete_clip_by_id_on(
    project: &Project,
    track: usize,
    clip_id: u32,
) -> Result<Batch, EditError> {
    let ti = track;
    let track = track_at(project, ti)?;
    let si = track
        .clip_or_text_index(clip_id)
        .ok_or(EditError::ClipNotFound(clip_id))?;
    let seg = track.segments[si].clone();
    match seg {
        // Found by clip/text id, so a transition here is impossible.
        Segment::Transition(_) | Segment::Gap(_) => Err(EditError::ClipNotFound(clip_id)),
        Segment::Clip(c) => delete_segment_leaving_gap(
            project,
            ti,
            si,
            Segment::Clip(c),
            format!("delete clip #{clip_id} (gap left behind)"),
        ),
        Segment::Text(t) => delete_segment_leaving_gap(
            project,
            ti,
            si,
            Segment::Text(t),
            format!("delete text #{clip_id} (gap left behind)"),
        ),
    }
}

/// The timeline span a whole-segment Extract `[start..=end]` removes from the
/// track, including boundary blends that disappear with the range. Unlike a
/// single delete, a range can swallow a boundary transition without restoring
/// a handle (stale neighbour or no left neighbour), so that blend's span is
/// part of the removed interval. A lone transition keeps the `dd` shape and
/// returns `None`, letting the structural diff plan the sync.
pub(crate) fn removed_range_span(
    project: &Project,
    track: usize,
    start: usize,
    end: usize,
) -> Result<Option<RemovedSpan>, EditError> {
    let tr = track_at(project, track)?;
    let mut start = start;
    let mut end = end;
    if start > 0 && matches!(tr.segments[start - 1], Segment::Transition(_)) {
        start -= 1;
    }
    if end + 1 < tr.segments.len() && matches!(tr.segments[end + 1], Segment::Transition(_)) {
        end += 1;
    }
    if start == end && matches!(tr.segments[start], Segment::Transition(_)) {
        return Ok(None);
    }
    let mut span_start = tr.start_of(start);
    let mut span_end = tr.start_of(end) + tr.segments[end].duration();
    if let Segment::Transition(blend) = &tr.segments[start] {
        let far = start.checked_sub(1).and_then(|i| tr.segments.get(i));
        if restores_left(far, blend) || matches!(far, Some(Segment::Gap(_))) {
            span_start = tr.start_of(start) + blend.dur;
        }
    }
    if let Segment::Transition(blend) = &tr.segments[end] {
        let far = tr.segments.get(end + 1);
        if restores_right(far, blend) || matches!(far, Some(Segment::Gap(_))) {
            span_end = tr.start_of(end);
        }
    }
    Ok(Some(RemovedSpan::new(span_start, span_end)))
}

/// Remove a contiguous inclusive range of whole segments in one undo step.
/// With `ripple` (Extract) a transition inside the range is removed with its
/// neighbours: the first blend gives its left handle back to the surviving
/// left segment, the last blend gives its right handle back, and interior
/// blends disappear with the range. A range that is exactly one transition
/// keeps the `dd` semantics (gap spans are preserved when there is no clip
/// handle to restore).
///
/// Without `ripple` the range is lifted: the same timeline span becomes one
/// gap, so followers stay put and boundary gaps merge. A blend inside the
/// range is dropped with its borrowed handle — the range's whole span is
/// replaced, never rewritten into an outside neighbour — which is coherent
/// for every whole-segment range and needs no refusal.
pub fn delete_range_on(
    project: &Project,
    track: usize,
    start: usize,
    end: usize,
    ripple: bool,
) -> Result<Batch, EditError> {
    let tr = track_at(project, track)?;
    let requested = (start, end);
    // Name the index that is actually out of range: the probe showed
    // `--from-seg 0 --to-seg 9` blaming index 0, which exists.
    if let Some(index) = [end, start]
        .into_iter()
        .find(|index| *index >= tr.segments.len())
    {
        return Err(EditError::SegmentNotFound(index));
    }
    if start > end {
        return Err(EditError::SegmentNotFound(start));
    }
    // A segment beside a transition is one of its sides: selecting it also
    // selects the blend, so the other side gets its borrowed length back.
    let mut start = start;
    let mut end = end;
    if start > 0 && matches!(tr.segments[start - 1], Segment::Transition(_)) {
        start -= 1;
    }
    if end + 1 < tr.segments.len() && matches!(tr.segments[end + 1], Segment::Transition(_)) {
        end += 1;
    }
    if !ripple {
        return lift_range(project, track, start, end);
    }
    if start == end
        && let Segment::Transition(t) = tr.segments[start].clone()
    {
        return delete_transition_on(project, track, start, t);
    }
    if tr.segments[start..=end]
        .iter()
        .any(|s| matches!(s, Segment::Transition(_)))
    {
        let span = removed_range_span(project, track, requested.0, requested.1)?;
        let batch = delete_range_through_transitions(project, track, start, end)?;
        return planned_removal(project, track, batch, span.map(|s| s.start));
    }
    let mut ops = Vec::with_capacity(end - start + 1);
    for index in (start..=end).rev() {
        ops.push(EditOp::Remove {
            track,
            index,
            segment: tr.segments[index].clone(),
        });
    }
    // The removal joins the two survivors: fold them when seamless, exactly
    // as a one-segment delete does — two adjacent gaps (or two halves of one
    // clip) must not be left behind. The descending removals put the right
    // neighbour at `start`.
    let seam = (start > 0 && end + 1 < tr.segments.len())
        .then(|| merge_pair(&tr.segments[start - 1], &tr.segments[end + 1]))
        .flatten();
    let merged = seam.is_some();
    if let Some(joined) = seam {
        ops.push(EditOp::Replace {
            track,
            index: start - 1,
            before: tr.segments[start - 1].clone(),
            after: joined,
        });
        ops.push(EditOp::Remove {
            track,
            index: start,
            segment: tr.segments[end + 1].clone(),
        });
    }
    let mut desc = format!("deleted {} segment(s)", end - start + 1);
    if merged {
        desc += " (merged the new seam)";
    }
    let batch = Batch::new(ops, desc);
    let span = removed_range_span(project, track, requested.0, requested.1)?;
    planned_removal(project, track, batch, span.map(|s| s.start))
}

/// Lift `[start, end]`: the range's exact timeline span becomes one gap, so
/// followers (and every other track) stay put. A boundary gap absorbs it and
/// two surviving gaps fold, keeping the "never two adjacent gaps" shape.
/// Transitions in the range are dropped with the span they owned; their
/// outside neighbours keep the handles they already had, which is coherent
/// because no outside segment is rewritten.
fn lift_range(
    project: &Project,
    track: usize,
    start: usize,
    end: usize,
) -> Result<Batch, EditError> {
    let before = track_at(project, track)?.segments.clone();
    let mut duration = Seconds::from_integer(0);
    for segment in &before[start..=end] {
        duration = checked_add(&duration, &segment.duration())
            .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    }
    let mut after = before[..start].to_vec();
    let mut suffix = before[end + 1..].to_vec();
    if let Some(Segment::Gap(gap)) = after.last_mut() {
        gap.duration = checked_add(&gap.duration, &duration)
            .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    } else {
        after.push(Segment::Gap(Gap { duration }));
    }
    if let (Some(Segment::Gap(left)), Some(Segment::Gap(right))) =
        (after.last_mut(), suffix.first())
    {
        left.duration = checked_add(&left.duration, &right.duration)
            .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
        suffix.remove(0);
    }
    after.extend(suffix);
    if after == before {
        // Lifting an isolated gap is already the no-op it asks for.
        return Ok(Batch {
            ops: Vec::new(),
            desc: format!("lifted {} segment(s)", end - start + 1),
            ..Batch::default()
        });
    }
    Ok(super::replace_track_batch(
        track,
        &before,
        after,
        format!("lifted {} segment(s)", end - start + 1),
    ))
}

/// A range that contains a transition can change both boundary neighbours;
/// build the resulting track once and swap it in as one history batch.
fn delete_range_through_transitions(
    project: &Project,
    track: usize,
    start: usize,
    end: usize,
) -> Result<Batch, EditError> {
    let before = track_at(project, track)?.segments.clone();
    let mut after = before[..start].to_vec();
    let mut suffix = before[end + 1..].to_vec();

    // A transition at the range's left edge still owns the surviving left
    // neighbour's tail. If that neighbour is a gap, its span stays a gap
    // (the `dd` rule when no clip handle can be restored).
    if let Segment::Transition(t) = &before[start]
        && let Some(left) = after.last_mut()
        && !restore_left(left, t)
        && let Segment::Gap(gap) = left
    {
        gap.duration += t.dur;
    }

    // The symmetric right edge.
    if let Segment::Transition(t) = &before[end]
        && let Some(right) = suffix.first_mut()
        && !restore_right(right, t)
        && let Segment::Gap(gap) = right
    {
        gap.duration += t.dur;
    }

    // The removal joins two gaps: fold them so the track never holds two
    // adjacent Gap segments.
    if let (Some(Segment::Gap(left)), Some(Segment::Gap(right))) =
        (after.last_mut(), suffix.first())
    {
        left.duration += right.duration;
        suffix.remove(0);
    }
    after.extend(suffix);

    Ok(super::replace_track_batch(
        track,
        &before,
        after,
        format!(
            "deleted {} segment(s) (through transitions)",
            end - start + 1
        ),
    ))
}

fn restores_left(segment: Option<&Segment>, blend: &Transition) -> bool {
    let (Some(Segment::Clip(left)), TransitionSource::Clip { asset, src_in, .. }) =
        (segment, &blend.a)
    else {
        return false;
    };
    left.asset == *asset && left.asset_out == *src_in
}

fn restores_right(segment: Option<&Segment>, blend: &Transition) -> bool {
    let (Some(Segment::Clip(right)), TransitionSource::Clip { asset, src_out, .. }) =
        (segment, &blend.b)
    else {
        return false;
    };
    right.asset == *asset && right.asset_in == *src_out
}

fn restore_left(segment: &mut Segment, transition: &Transition) -> bool {
    let (
        Segment::Clip(left),
        TransitionSource::Clip {
            asset,
            src_in,
            src_out,
            ..
        },
    ) = (segment, &transition.a)
    else {
        return false;
    };
    if left.asset != *asset || left.asset_out != *src_in {
        return false;
    }
    left.asset_out = *src_out;
    true
}

fn restore_right(segment: &mut Segment, transition: &Transition) -> bool {
    let (
        Segment::Clip(right),
        TransitionSource::Clip {
            asset,
            src_in,
            src_out,
            ..
        },
    ) = (segment, &transition.b)
    else {
        return false;
    };
    if right.asset != *asset || right.asset_in != *src_out {
        return false;
    }
    right.asset_in = *src_in;
    true
}
