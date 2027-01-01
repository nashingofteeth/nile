//! Range inserts, the cross-track ripple, and the span-removal half of a sync.

use std::collections::HashSet;

use crate::project::Project;
use crate::time::{Seconds, checked_sub};
use crate::timeline::{Gap, MAX_TIMELINE_SECONDS, Segment, Track, TransitionSource};

use super::super::util::{
    at_least_a_frame, merge_pair, replace_with_many, secs_f64, snap, split_sides, stamp, track_at,
};
use super::super::{Batch, EditError, EditOp, planned};
use super::paste::{reanchor_pasted_blend, reanchor_trailing_blend};

/// Insert a gap of `dur` on every track except `except`, so a ripple insert
/// keeps the timeline in sync. A track with nothing at or after `at` has
/// nothing to shift; a blend at `at` takes the gap at its start rather than
/// being split. `next` is the shared id counter (see
/// `insert_segments_on_with`): every split half takes a fresh id, so callers
/// that planned other inserts against the same project must seed it past them.
pub fn ripple_other_tracks(
    project: &Project,
    except: usize,
    at: f64,
    dur: Seconds,
    next: &mut Option<u32>,
) -> Result<Vec<EditOp>, EditError> {
    ripple_other_tracks_skipping(project, except, at, dur, next, &HashSet::new())
}

/// [`ripple_other_tracks`] with tracks a linked edit already moved excluded:
/// a link member is shifted once by its own group edit, never again by the
/// base-track sync ripple.
pub fn ripple_other_tracks_skipping(
    project: &Project,
    except: usize,
    at: f64,
    dur: Seconds,
    next: &mut Option<u32>,
    skip: &HashSet<usize>,
) -> Result<Vec<EditOp>, EditError> {
    if dur <= Seconds::from_integer(0) {
        return Ok(Vec::new());
    }
    let at = snap(project, at)?;
    let gap = Segment::Gap(Gap { duration: dur });
    let mut ops = Vec::new();
    for (ti, tr) in project.timeline.tracks.iter().enumerate() {
        if ti == except
            || skip.contains(&ti)
            || !tr.sync
            || tr.segments.is_empty()
            || tr.end() <= at
        {
            continue;
        }
        let insert_at = match tr.index_at(at) {
            Some(si) if matches!(tr.segments[si], Segment::Transition(_)) => tr.start_of(si),
            // At a blend's far edge the gap moves with the incoming clip: it
            // belongs before the blend, not between the blend and that clip.
            Some(si)
                if tr.start_of(si) == at
                    && si > 0
                    && matches!(tr.segments[si], Segment::Clip(_))
                    && matches!(
                        &tr.segments[si - 1],
                        Segment::Transition(t)
                            if matches!(t.b, TransitionSource::Clip { .. })
                    ) =>
            {
                tr.start_of(si - 1)
            }
            _ => at,
        };
        // The sync gap moves a blend with its incoming clip (see
        // `insert_gap_on`), so it must not try to re-anchor the blend's near
        // side to gap material that cannot supply a handle.
        let (batch, _start) = insert_segments_on_with(
            project,
            ti,
            secs_f64(&insert_at),
            std::slice::from_ref(&gap),
            next,
            false,
            false,
        )?;
        ops.extend(batch.ops);
    }
    Ok(ops)
}

/// Remove the timeline span `[start, end)` from `track`, leaving everything
/// outside it untouched. This is the other-track half of a base-track sync
/// ripple: a hard time removal, not a blend-aware delete, so a transition
/// wholly inside the span is dropped without restoring its handles.
pub fn remove_span_on(
    project: &Project,
    track: usize,
    start: Seconds,
    end: Seconds,
    next_id: &mut Option<u32>,
) -> Result<Batch, EditError> {
    remove_span_on_reserving(project, track, start, end, next_id, &HashSet::new())
}

/// [`remove_span_on`] with ids reserved for payload segments: a split piece
/// must not consume an explicit id the replacement is about to insert.
pub fn remove_span_on_reserving(
    project: &Project,
    track: usize,
    start: Seconds,
    end: Seconds,
    next_id: &mut Option<u32>,
    reserved: &HashSet<u32>,
) -> Result<Batch, EditError> {
    remove_span_on_with(SpanRemoval {
        project,
        track,
        start,
        end,
        next_id,
        reserved,
        validate_splice: true,
    })
}

/// The removal half of a range replacement: the payload inserted immediately
/// after can re-anchor a splice-boundary blend, so the caller validates the
/// combined result instead of refusing the interim transition state.
pub(crate) fn remove_span_on_reserving_lenient(
    project: &Project,
    track: usize,
    start: Seconds,
    end: Seconds,
    next_id: &mut Option<u32>,
    reserved: &HashSet<u32>,
) -> Result<Batch, EditError> {
    remove_span_on_with(SpanRemoval {
        project,
        track,
        start,
        end,
        next_id,
        reserved,
        validate_splice: false,
    })
}

struct SpanRemoval<'a> {
    project: &'a Project,
    track: usize,
    start: Seconds,
    end: Seconds,
    next_id: &'a mut Option<u32>,
    reserved: &'a HashSet<u32>,
    validate_splice: bool,
}

fn remove_span_on_with(args: SpanRemoval<'_>) -> Result<Batch, EditError> {
    let SpanRemoval {
        project,
        track,
        start,
        end,
        next_id,
        reserved,
        validate_splice,
    } = args;
    let tr = track_at(project, track)?;
    let total = tr.end();
    let zero = Seconds::from_integer(0);
    let start = if start < zero { zero } else { start };
    let end = if end > total { total } else { end };
    if end <= start {
        return Ok(Batch {
            ops: Vec::new(),
            desc: "sync ripple: nothing to remove".to_string(),
            ..Batch::default()
        });
    }
    let before = tr.segments.clone();
    let si = tr.index_at(start).ok_or(EditError::NoSegment)?;
    let si_start = tr.start_of(si);
    if matches!(before[si], Segment::Transition(_)) && start > si_start {
        return Err(EditError::Transition);
    }
    let ei = if end >= total {
        before.len()
    } else {
        tr.index_at(end).ok_or(EditError::NoSegment)?
    };
    if ei < before.len() {
        let ei_start = tr.start_of(ei);
        if matches!(before[ei], Segment::Transition(_)) && end > ei_start {
            return Err(EditError::Transition);
        }
    }

    let mut after = before[..si].to_vec();
    if start > si_start {
        let (left, _) =
            split_segment_at(project, &before[si], start - si_start, next_id, reserved)?;
        after.push(left);
    }
    let mut suffix = Vec::new();
    if end < total && end > tr.start_of(ei) {
        let (_, right) = split_segment_at(
            project,
            &before[ei],
            end - tr.start_of(ei),
            next_id,
            reserved,
        )?;
        suffix.push(right);
        suffix.extend_from_slice(&before[ei + 1..]);
    } else {
        suffix.extend_from_slice(&before[ei..]);
    }
    let left_splice = matches!(after.last(), Some(Segment::Transition(_)));
    let right_splice = matches!(suffix.first(), Some(Segment::Transition(_)));
    let left_index = left_splice.then(|| after.len() - 1);
    if let (Some(left), Some(right)) = (after.last(), suffix.first())
        && let Some(merged) = merge_pair(left, right)
    {
        after.pop();
        after.push(merged);
        suffix.remove(0);
    }
    let right_index = right_splice.then_some(after.len());
    after.extend(suffix);
    if validate_splice {
        // A surviving blend at the splice or at a new track end may have lost
        // the neighbour it borrowed its side from; validate only those blends
        // so a black-sided fade or a gap-crossing blend with its own neighbour
        // is not over-refused.
        for index in [left_index, right_index, Some(0), after.len().checked_sub(1)]
            .into_iter()
            .flatten()
        {
            if crate::project::check_transition_at(&after, index).is_err() {
                return Err(EditError::Transition);
            }
        }
    }
    Ok(super::replace_track_batch(
        track,
        &before,
        after,
        format!(
            "sync ripple (removed {} to {})",
            stamp(project, &start),
            stamp(project, &end)
        ),
    ))
}

/// Take the next segment id from a shared counter.
///
/// Delegates to [`Project::take_clip_id`]: `u32::MAX` is reserved, so spending
/// `u32::MAX - 1` leaves `None` and a second allocation refuses instead of
/// aliasing the last id. The batch is refused before anything is applied.
fn take_id(next: &mut Option<u32>) -> Result<u32, EditError> {
    Ok(Project::take_clip_id(next)?)
}

fn take_id_avoiding(next: &mut Option<u32>, reserved: &HashSet<u32>) -> Result<u32, EditError> {
    loop {
        let id = take_id(next)?;
        if !reserved.contains(&id) {
            return Ok(id);
        }
    }
}

/// Split one segment at a timeline offset. Transitions cannot be split; the
/// caller guards those boundaries before calling.
fn split_segment_at(
    project: &Project,
    seg: &Segment,
    offset: Seconds,
    next_id: &mut Option<u32>,
    reserved: &HashSet<u32>,
) -> Result<(Segment, Segment), EditError> {
    match seg {
        Segment::Clip(c) => {
            at_least_a_frame(project, &offset)?;
            at_least_a_frame(project, &(c.duration() - offset))?;
            let left = c.split_left_at(offset)?;
            let mut right = c.split_right_at(offset)?;
            right.id = take_id_avoiding(next_id, reserved)?;
            right.link = None;
            Ok((Segment::Clip(left), Segment::Clip(right)))
        }
        Segment::Gap(g) => {
            let (left, right) = (offset, g.duration - offset);
            at_least_a_frame(project, &left)?;
            at_least_a_frame(project, &right)?;
            Ok((
                Segment::Gap(Gap { duration: left }),
                Segment::Gap(Gap { duration: right }),
            ))
        }
        Segment::Transition(_) => Err(EditError::Transition),
        // A text segment cannot be cut in two (v1).
        Segment::Text(_) => Err(EditError::TextSplit),
        Segment::Adjustment(a) => {
            at_least_a_frame(project, &offset)?;
            at_least_a_frame(project, &(a.duration - offset))?;
            let left = a.split_left_at(offset);
            let mut right = a.split_right_at(offset)?;
            right.id = take_id_avoiding(next_id, reserved)?;
            Ok((Segment::Adjustment(left), Segment::Adjustment(right)))
        }
        Segment::Sequence(n) => {
            let dur = n
                .checked_duration()
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            at_least_a_frame(project, &offset)?;
            let remainder =
                checked_sub(&dur, &offset).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            at_least_a_frame(project, &remainder)?;
            let left = n.split_left_at(offset)?;
            let mut right = n.split_right_at(offset)?;
            right.id = take_id_avoiding(next_id, reserved)?;
            Ok((Segment::Sequence(left), Segment::Sequence(right)))
        }
    }
}

/// Insert whole segments at any playhead, giving copied clips/transitions
/// fresh ids. A playhead inside a clip or gap splits that segment first; a
/// playhead inside a transition is refused because a blend owns both sides.
/// No overwrite: this is the `P`/ripple-insert shape. Visual paste uses it.
pub fn insert_segments_on(
    project: &Project,
    track: usize,
    at: f64,
    segments: &[Segment],
) -> Result<Batch, EditError> {
    insert_segments_on_segments(project, track, at, segments, true, false)
}

/// Wire `ReplaceRange.segments`: keep validated explicit ids (`0` allocates).
pub fn insert_segments_on_explicit(
    project: &Project,
    track: usize,
    at: f64,
    segments: &[Segment],
) -> Result<Batch, EditError> {
    insert_segments_on_segments(project, track, at, segments, true, true)
}

/// [`insert_segments_on`] with explicit blend-boundary handling. A paste range
/// is an edit, not the sync's gap insert: it must re-anchor a blend it lands
/// beside, or refuse when the payload cannot supply the handle.
fn insert_segments_on_segments(
    project: &Project,
    track: usize,
    at: f64,
    segments: &[Segment],
    reanchor: bool,
    explicit_ids: bool,
) -> Result<Batch, EditError> {
    if matches!(
        (segments.first(), segments.last()),
        (Some(Segment::Transition(_)), _) | (_, Some(Segment::Transition(_)))
    ) {
        return Err(EditError::RangeTransition);
    }
    // A gap-only payload (or an insert with no split) takes no id; keep the
    // cursor lazy so a full space only refuses when a payload/split needs one.
    let mut next = project.next_clip_id().ok();
    let (batch, _start) = insert_segments_on_with(
        project,
        track,
        at,
        segments,
        &mut next,
        reanchor,
        explicit_ids,
    )?;
    planned(project, track, batch)
}

/// [`insert_segments_on`] drawing fresh ids from `next` instead of the
/// project's own counter. A caller planning several inserts against the same
/// pre-edit project (the base-track sync ripple) must share one counter, or
/// two tracks end up with the same split-half id. `reanchor` is false for a
/// sync gap, which moves a blend with its incoming clip instead.
///
/// Returns the batch and the old-timeline point where growth lands.
pub(super) fn insert_segments_on_with(
    project: &Project,
    track: usize,
    at: f64,
    segments: &[Segment],
    next: &mut Option<u32>,
    reanchor: bool,
    explicit_ids: bool,
) -> Result<(Batch, Seconds), EditError> {
    if segments.is_empty() {
        return Err(EditError::NoSegment);
    }
    let zero = Seconds::from_integer(0);
    let t = snap(project, at)?;
    let tr = track_at(project, track)?;
    if tr.segments.is_empty() && t < zero {
        return Err(EditError::NoSegment);
    }
    let payload = fresh_payload(project, segments, next, explicit_ids)?;
    let desc = format!(
        "pasted {} segment(s) at {}",
        payload.len(),
        stamp(project, &t)
    );
    let boundary = if reanchor {
        blend_boundary_ops(project, track, tr, &t, &payload)?
    } else {
        Vec::new()
    };

    let (mut batch, start) = if t <= zero {
        (plain_insert(track, tr, 0, payload, &desc), zero)
    } else if t >= tr.end() {
        let end = tr.end();
        if t == end {
            (
                plain_insert(track, tr, tr.segments.len(), payload, &desc),
                end,
            )
        } else {
            // Past the end: the void from the track end to `t` is one gap
            // (coalesced with a trailing gap and a gap payload), never a
            // silent clamp to the track end.
            let void = checked_sub(&t, &end).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            let mut pieces = Vec::with_capacity(payload.len() + 1);
            if void > zero {
                pieces.push(Segment::Gap(Gap { duration: void }));
            }
            pieces.extend(payload);
            let pieces = coalesce_gaps(pieces);
            (
                plain_insert(
                    track,
                    tr,
                    tr.segments.len(),
                    pieces,
                    &format!("{desc} (after a gap)"),
                ),
                end,
            )
        }
    } else {
        insert_inside_segment(project, track, tr, t, payload, &desc, next)?
    };
    if !boundary.is_empty() {
        let mut ops = boundary;
        ops.append(&mut batch.ops);
        batch.ops = ops;
    }
    Ok((batch, start))
}

#[allow(clippy::too_many_arguments)]
fn insert_inside_nested(
    project: &Project,
    track: usize,
    tr: &Track,
    si: usize,
    seg: &Segment,
    n: &crate::timeline::NestedSequence,
    offset: Seconds,
    payload: Vec<Segment>,
    desc: &str,
    next: &mut Option<u32>,
    t: Seconds,
    seg_start: Seconds,
) -> Result<(Batch, Seconds), EditError> {
    let dur = n
        .checked_duration()
        .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let (head_ok, tail_ok) = split_sides(project, dur, offset);
    if !head_ok {
        return Ok((plain_insert(track, tr, si, payload, desc), seg_start));
    }
    if !tail_ok {
        return Ok((
            plain_insert(track, tr, si + 1, payload, desc),
            seg_start + dur,
        ));
    }
    let left = Segment::Sequence(n.split_left_at(offset)?);
    let mut right = n.split_right_at(offset)?;
    right.id = take_id(next)?;
    let mut pieces = vec![left];
    pieces.extend(payload);
    pieces.push(Segment::Sequence(right));
    let batch = Batch {
        ops: replace_with_many(track, si, seg, pieces),
        desc: format!("{desc} (split nested sequence #{})", n.id),
        ..Batch::default()
    };
    Ok((batch, t))
}

fn insert_inside_segment(
    project: &Project,
    track: usize,
    tr: &Track,
    t: Seconds,
    payload: Vec<Segment>,
    desc: &str,
    next: &mut Option<u32>,
) -> Result<(Batch, Seconds), EditError> {
    let zero = Seconds::from_integer(0);
    let si = tr.index_at(t).ok_or(EditError::NoSegment)?;
    let seg = tr.segments[si].clone();
    let seg_start = tr.start_of(si);
    let offset = t - seg_start;
    if offset <= zero {
        return Ok((plain_insert(track, tr, si, payload, desc), seg_start));
    }
    match &seg {
        Segment::Transition(_) => Err(EditError::PasteTransition),
        Segment::Text(_) => Err(EditError::TextSplit),
        Segment::Sequence(n) => insert_inside_nested(
            project, track, tr, si, &seg, n, offset, payload, desc, next, t, seg_start,
        ),
        Segment::Adjustment(a) => {
            let (head_ok, tail_ok) = split_sides(project, a.duration, offset);
            if !head_ok {
                return Ok((plain_insert(track, tr, si, payload, desc), seg_start));
            }
            if !tail_ok {
                return Ok((
                    plain_insert(track, tr, si + 1, payload, desc),
                    seg_start + a.duration,
                ));
            }
            let left = Segment::Adjustment(a.split_left_at(offset));
            let mut right = a.split_right_at(offset)?;
            right.id = take_id(next)?;
            let right = Segment::Adjustment(right);
            let mut pieces = vec![left];
            pieces.extend(payload);
            pieces.push(right);
            let batch = Batch {
                ops: replace_with_many(track, si, &seg, pieces),
                desc: format!("{desc} (split adjustment #{})", a.id),
                ..Batch::default()
            };
            Ok((batch, t))
        }
        Segment::Gap(g) => {
            let (head_ok, tail_ok) = split_sides(project, g.duration, offset);
            if !head_ok {
                return Ok((plain_insert(track, tr, si, payload, desc), seg_start));
            }
            if !tail_ok {
                return Ok((
                    plain_insert(track, tr, si + 1, payload, desc),
                    seg_start + g.duration,
                ));
            }
            let mut pieces = vec![Segment::Gap(Gap { duration: offset })];
            pieces.extend(payload);
            pieces.push(Segment::Gap(Gap {
                duration: g.duration - offset,
            }));
            let batch = Batch {
                ops: replace_with_many(track, si, &seg, coalesce_gaps(pieces)),
                desc: format!("{desc} (split the gap)"),
                ..Batch::default()
            };
            Ok((batch, t))
        }
        Segment::Clip(c) => {
            let (head_ok, tail_ok) = split_sides(project, c.duration(), offset);
            if !head_ok {
                return Ok((plain_insert(track, tr, si, payload, desc), seg_start));
            }
            if !tail_ok {
                return Ok((
                    plain_insert(track, tr, si + 1, payload, desc),
                    seg_start + c.duration(),
                ));
            }
            let left = Segment::Clip(c.split_left_at(offset)?);
            let mut right = c.split_right_at(offset)?;
            right.id = take_id(next)?;
            right.link = None;
            let right = Segment::Clip(right);
            let mut pieces = vec![left];
            pieces.extend(payload);
            pieces.push(right);
            let batch = Batch {
                ops: replace_with_many(track, si, &seg, pieces),
                desc: format!("{desc} (split clip #{})", c.id),
                ..Batch::default()
            };
            Ok((batch, t))
        }
    }
}

/// Re-anchor an existing blend whose neighbour changes when a range lands at
/// its start or far edge. The payload's edge must be a clip that can supply the
/// near handle; a gap or transition cannot, so refuse instead of leaving the
/// blend pointing at overwritten material.
fn blend_boundary_ops(
    project: &Project,
    track: usize,
    tr: &Track,
    t: &Seconds,
    payload: &[Segment],
) -> Result<Vec<EditOp>, EditError> {
    if *t == tr.end() {
        return reanchor_trailing_blend(project, tr, track, *t, payload.first());
    }
    let mut ops = Vec::new();
    let Some(si) = tr.index_at(*t) else {
        return Ok(ops);
    };
    if tr.start_of(si) != *t {
        return Ok(ops);
    }
    // A blend starting at `t`: its `a` side follows the payload's last clip.
    if let Segment::Transition(blend) = &tr.segments[si] {
        let Segment::Clip(piece) = payload.last().ok_or(EditError::NoSegment)? else {
            return Err(EditError::RangeTransition);
        };
        let next = reanchor_pasted_blend(project, blend, true, piece)?;
        ops.push(EditOp::Replace {
            track,
            index: si,
            before: Segment::Transition(blend.clone()),
            after: Segment::Transition(next),
        });
    }
    // A blend ending at `t`: its `b` side follows the payload's first clip.
    if si > 0
        && let Segment::Transition(blend) = &tr.segments[si - 1]
    {
        let Segment::Clip(piece) = payload.first().ok_or(EditError::NoSegment)? else {
            return Err(EditError::RangeTransition);
        };
        let next = reanchor_pasted_blend(project, blend, false, piece)?;
        ops.push(EditOp::Replace {
            track,
            index: si - 1,
            before: Segment::Transition(blend.clone()),
            after: Segment::Transition(next),
        });
    }
    Ok(ops)
}

/// Insert a payload between existing segments, folding a leading/trailing
/// gap into a neighbouring gap so a cut paste never leaves two adjacent gaps.
pub(super) fn plain_insert(
    track: usize,
    tr: &Track,
    index: usize,
    mut payload: Vec<Segment>,
    desc: &str,
) -> Batch {
    let mut ops = Vec::new();
    let prev_gap = index > 0 && matches!(tr.segments.get(index - 1), Some(Segment::Gap(_)));
    let next_gap =
        index < tr.segments.len() && matches!(tr.segments.get(index), Some(Segment::Gap(_)));

    // One gap pasted between two gaps: fuse all three in one step.
    if prev_gap
        && next_gap
        && payload.len() == 1
        && matches!(payload.first(), Some(Segment::Gap(_)))
    {
        let previous = tr.segments[index - 1].clone();
        let next = tr.segments[index].clone();
        ops.push(EditOp::Replace {
            track,
            index: index - 1,
            before: previous.clone(),
            after: Segment::Gap(Gap {
                duration: previous.duration() + payload[0].duration() + next.duration(),
            }),
        });
        ops.push(EditOp::Remove {
            track,
            index,
            segment: next,
        });
        return Batch {
            ops,
            desc: desc.to_string(),
            ..Batch::default()
        };
    }

    if prev_gap && matches!(payload.first(), Some(Segment::Gap(_))) {
        let previous = tr.segments[index - 1].clone();
        let mut merged = previous.clone();
        let add = payload.remove(0).duration();
        if let Segment::Gap(gap) = &mut merged {
            gap.duration += add;
        }
        ops.push(EditOp::Replace {
            track,
            index: index - 1,
            before: previous,
            after: merged,
        });
    }

    let mut next_merged = None;
    if next_gap
        && matches!(payload.last(), Some(Segment::Gap(_)))
        && let Some(last) = payload.pop()
    {
        let next = tr.segments[index].clone();
        let mut merged = next.clone();
        if let Segment::Gap(gap) = &mut merged {
            gap.duration += last.duration();
        }
        next_merged = Some((next, merged));
    }

    let inserted = payload.len();
    for (i, segment) in payload.into_iter().enumerate() {
        ops.push(EditOp::Insert {
            track,
            index: index + i,
            segment,
        });
    }
    if let Some((before, after)) = next_merged {
        ops.push(EditOp::Replace {
            track,
            index: index + inserted,
            before,
            after,
        });
    }
    Batch {
        ops,
        desc: desc.to_string(),
        ..Batch::default()
    }
}

fn fresh_payload(
    project: &Project,
    segments: &[Segment],
    next: &mut Option<u32>,
    explicit_ids: bool,
) -> Result<Vec<Segment>, EditError> {
    let mut used: HashSet<u32> = project
        .timeline
        .tracks
        .iter()
        .flat_map(|track| &track.segments)
        .flat_map(|segment| match segment {
            Segment::Clip(c) => vec![c.id],
            Segment::Transition(t) => {
                let mut ids = vec![t.id];
                if let Some(owner) = t.a.owner() {
                    ids.push(owner);
                }
                if let Some(owner) = t.b.owner() {
                    ids.push(owner);
                }
                ids
            }
            Segment::Text(t) => vec![t.id],
            Segment::Adjustment(a) => vec![a.id],
            Segment::Sequence(n) => vec![n.id],
            Segment::Gap(_) => Vec::new(),
        })
        .collect();
    let resolve = |id: u32,
                   used: &mut HashSet<u32>,
                   next: &mut Option<u32>|
     -> Result<u32, EditError> {
        if !explicit_ids || id == 0 {
            loop {
                let fresh = take_id(next)?;
                if used.insert(fresh) {
                    return Ok(fresh);
                }
            }
        }
        if id == u32::MAX {
            return Err(EditError::InvalidSegment(format!(
                "segment id {id} is reserved"
            )));
        }
        if !used.insert(id) {
            return Err(
                crate::project::ProjectError::SegmentDuplicate(project.active_id(), id).into(),
            );
        }
        if next.as_ref().is_some_and(|cursor| *cursor <= id) {
            *next = id.checked_add(1).filter(|id| *id != u32::MAX);
        }
        Ok(id)
    };
    let mut out = Vec::with_capacity(segments.len());
    for segment in segments {
        let mut segment = segment.clone();
        match &mut segment {
            Segment::Clip(c) => c.id = resolve(c.id, &mut used, next)?,
            Segment::Transition(t) => {
                t.id = resolve(t.id, &mut used, next)?;
                for side in [&mut t.a, &mut t.b] {
                    if let TransitionSource::Clip { owner, .. } = side
                        && let Some(owner) = owner
                    {
                        *owner = resolve(*owner, &mut used, next)?;
                    }
                }
            }
            Segment::Text(t) => t.id = resolve(t.id, &mut used, next)?,
            Segment::Adjustment(a) => a.id = resolve(a.id, &mut used, next)?,
            Segment::Sequence(n) => n.id = resolve(n.id, &mut used, next)?,
            Segment::Gap(_) => {}
        }
        out.push(segment);
    }
    Ok(out)
}

/// Keep the "never two adjacent gaps" invariant after splitting a gap and
/// pasting a range whose edge is also a gap.
fn coalesce_gaps(pieces: Vec<Segment>) -> Vec<Segment> {
    let mut out: Vec<Segment> = Vec::with_capacity(pieces.len());
    for piece in pieces {
        if let Some(Segment::Gap(previous)) = out.last_mut()
            && let Segment::Gap(next) = &piece
        {
            previous.duration += next.duration;
            continue;
        }
        out.push(piece);
    }
    out
}
