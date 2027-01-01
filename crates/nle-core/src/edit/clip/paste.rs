//! Paste: replace (`p`) and ripple (`P`), plus the fresh-id cursor they share.

use crate::project::Project;
use crate::time::{Seconds, checked_add, checked_sub};
use crate::timeline::{
    Clip, Effect, Gap, MAX_TIMELINE_SECONDS, Segment, Transition, TransitionSource,
};

use super::super::extend::extend_gap_ending_at;
use super::super::transitions::ensure_blend_fits;
use super::super::util::{
    IdCursor, at_least_a_frame, checked_source_span, replace_with_many, segment_note, snap,
    split_sides, stamp, track_at, video_track_index,
};

fn id_cursor(project: &Project, explicit_ids: bool) -> IdCursor<'_> {
    if explicit_ids {
        IdCursor::with_explicit_ids(project)
    } else {
        IdCursor::new(project)
    }
}
use super::super::{Batch, EditError, EditOp, planned};
use super::gap::append_at_end;

/// `p` — replace-paste the clipboard onto the first video track.
pub fn paste(project: &Project, snapshot: &Segment, playhead: f64) -> Result<Batch, EditError> {
    paste_on(project, video_track_index(project)?, snapshot, playhead)
}

/// `P` — ripple-paste the clipboard onto the first video track.
pub fn paste_ripple(
    project: &Project,
    snapshot: &Segment,
    playhead: f64,
) -> Result<Batch, EditError> {
    paste_ripple_on(project, video_track_index(project)?, snapshot, playhead)
}

/// The pasted piece for a clipboard segment: a clip takes a fresh id, a
/// gap just carries its duration. A full-fade transition also takes a fresh
/// `owner_id` for the consumed clip id it carries.
pub(super) fn pasted_piece(snapshot: &Segment, new_id: u32, owner_id: Option<u32>) -> Segment {
    match snapshot {
        Segment::Clip(c) => Segment::Clip(Clip {
            id: new_id,
            asset: c.asset,
            asset_in: c.asset_in,
            asset_out: c.asset_out,
            speed: c.speed,
            effects: c.effects.clone(),
            link: None,
        }),
        Segment::Gap(g) => Segment::Gap(Gap {
            duration: g.duration,
        }),
        Segment::Transition(t) => {
            let mut tr = Transition {
                id: new_id,
                ..t.clone()
            };
            if let Some(owner_id) = owner_id {
                for side in [&mut tr.a, &mut tr.b] {
                    if let TransitionSource::Clip {
                        owner: owner @ Some(_),
                        ..
                    } = side
                    {
                        *owner = Some(owner_id);
                    }
                }
            }
            Segment::Transition(tr)
        }
        Segment::Text(t) => Segment::Text(crate::timeline::TextSegment {
            id: new_id,
            ..t.clone()
        }),
        Segment::Adjustment(a) => Segment::Adjustment(crate::timeline::AdjustmentSegment {
            id: new_id,
            ..a.clone()
        }),
        Segment::Sequence(n) => Segment::Sequence(crate::timeline::NestedSequence {
            id: new_id,
            ..n.clone()
        }),
    }
}

/// Paste the snapshot, allocating only when its kind carries an id. A
/// nonzero id in the payload is validated and kept; `0` asks for a fresh id.
fn pasted_with_id(
    ids: &mut IdCursor<'_>,
    snapshot: &Segment,
) -> Result<(Segment, Option<u32>), EditError> {
    match snapshot {
        Segment::Gap(_) => Ok((snapshot.clone(), None)),
        Segment::Clip(c) => {
            let id = ids.take_or_explicit(c.id)?;
            Ok((pasted_piece(snapshot, id, None), Some(id)))
        }
        Segment::Transition(t) => {
            let id = ids.take_or_explicit(t.id)?;
            let owner = [&t.a, &t.b]
                .into_iter()
                .find_map(|side| side.owner())
                .map(|old| ids.take_or_explicit(old))
                .transpose()?;
            Ok((pasted_piece(snapshot, id, owner), Some(id)))
        }
        Segment::Text(t) => {
            let id = ids.take_or_explicit(t.id)?;
            Ok((pasted_piece(snapshot, id, None), Some(id)))
        }
        Segment::Adjustment(a) => {
            let id = ids.take_or_explicit(a.id)?;
            Ok((pasted_piece(snapshot, id, None), Some(id)))
        }
        Segment::Sequence(n) => {
            let id = ids.take_or_explicit(n.id)?;
            Ok((pasted_piece(snapshot, id, None), Some(id)))
        }
    }
}

/// The `desc` label for a ripple paste, using the id actually spent.
fn inserted_label(snapshot: &Segment, payload_id: Option<u32>) -> String {
    match snapshot {
        Segment::Clip(_) => payload_id.map_or_else(
            || "clip inserted".to_string(),
            |id| format!("clip #{id} inserted"),
        ),
        Segment::Gap(_) => "gap inserted".to_string(),
        Segment::Transition(_) => "transition inserted".to_string(),
        Segment::Text(_) => "text inserted".to_string(),
        Segment::Adjustment(_) => "adjustment inserted".to_string(),
        Segment::Sequence(_) => "nested sequence inserted".to_string(),
    }
}

/// How far an overwrite paste reaches: the straddled segment containing the
/// paste end (`ei`, offset) and the exclusive segment bound to drop.
fn overwrite_target(
    track: &crate::timeline::Track,
    target: Seconds,
) -> Result<(Option<(usize, Seconds)>, usize), EditError> {
    if target < track.end() {
        let ei = track.index_at(target).ok_or(EditError::NoSegment)?;
        let off = checked_sub(&target, &track.start_of(ei))
            .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
        if off > Seconds::from_integer(0) || matches!(track.segments[ei], Segment::Gap(_)) {
            // A gap at the boundary is re-created so the payload's gap can
            // coalesce with it; a clip or blend survives whole.
            Ok((Some((ei, off)), ei + 1))
        } else {
            Ok((None, ei))
        }
    } else {
        Ok((None, track.segments.len()))
    }
}

/// A surviving blend beside the pasted span must stay contiguous with its
/// neighbour: the layer it now adjoins supplies its near handle. Re-anchor
/// the side to that clip (same rate and effects), and refuse when the new
/// neighbour has no handle for the blend.
pub(super) fn reanchor_pasted_blend(
    project: &Project,
    tr: &Transition,
    left: bool,
    neighbour: &Clip,
) -> Result<Transition, EditError> {
    if tr.a.owner().is_some() || tr.b.owner().is_some() {
        return Err(EditError::TransitionOnlySpan);
    }
    if neighbour.effects.iter().any(Effect::is_keyed) {
        return Err(EditError::KeyedCropTransition(neighbour.id));
    }
    let span =
        checked_source_span(neighbour, tr.dur).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let side = if left {
        // The blend owns the neighbour's post-roll: `src_in` is its out.
        TransitionSource::Clip {
            asset: neighbour.asset,
            src_in: neighbour.asset_out,
            src_out: checked_add(&neighbour.asset_out, &span)
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?,
            effects: neighbour.effects.clone(),
            owner: None,
        }
    } else {
        // The right neighbour's pre-roll: `src_out` is its in.
        TransitionSource::Clip {
            asset: neighbour.asset,
            src_in: checked_sub(&neighbour.asset_in, &span)
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?,
            src_out: neighbour.asset_in,
            effects: neighbour.effects.clone(),
            owner: None,
        }
    };
    let next = if left {
        Transition {
            a: side,
            ..tr.clone()
        }
    } else {
        Transition {
            b: side,
            ..tr.clone()
        }
    };
    ensure_blend_fits(project, &next)?;
    Ok(next)
}

/// A clip appended exactly at the end of a trailing blend re-anchors the
/// blend's `b` side to the new clip's pre-roll, keeping the blend contiguous
/// across a clip-to-black fade or an orphaned clip-to-clip splice. A
/// black-to-clip trailing span keeps its current side; past-the-end gaps or
/// non-clip payloads leave the blend untouched.
pub(super) fn reanchor_trailing_blend(
    project: &Project,
    track: &crate::timeline::Track,
    ti: usize,
    at: Seconds,
    first: Option<&Segment>,
) -> Result<Vec<EditOp>, EditError> {
    if at != track.end() {
        return Ok(Vec::new());
    }
    let Some(Segment::Transition(blend)) = track.segments.last() else {
        return Ok(Vec::new());
    };
    let Some(Segment::Clip(piece)) = first else {
        return Ok(Vec::new());
    };
    if matches!(blend.a, TransitionSource::Black) {
        return Ok(Vec::new());
    }
    if blend.a.owner().is_some() || blend.b.owner().is_some() {
        return Err(EditError::TransitionOnlySpan);
    }
    let prev = track
        .segments
        .len()
        .checked_sub(2)
        .and_then(|i| track.segments.get(i));
    if blend.is_transition_only(prev, None) {
        return Err(EditError::Transition);
    }
    let next = reanchor_pasted_blend(project, blend, false, piece)?;
    let index = track.segments.len() - 1;
    Ok(vec![EditOp::Replace {
        track: ti,
        index,
        before: Segment::Transition(blend.clone()),
        after: Segment::Transition(next),
    }])
}

fn append_at_end_with_blend(
    project: &Project,
    track: &crate::timeline::Track,
    ti: usize,
    t: Seconds,
    pasted: Segment,
) -> Result<Vec<EditOp>, EditError> {
    let end = track.end();
    let void = checked_sub(&t, &end).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let mut ops = if t == end {
        reanchor_trailing_blend(project, track, ti, t, Some(&pasted))?
    } else {
        Vec::new()
    };
    ops.extend(append_at_end(ti, track, void, pasted)?);
    Ok(ops)
}

/// An overwrite starting inside a blend: the surviving left clip gives up the
/// handle the blend borrowed, so extend its visible span up to the pasted
/// start. A black side (or a stale neighbour) has nothing to extend: refuse
/// naming the blend instead of turning the uncovered handle into black.
fn extend_left_through_blend(
    track: &crate::timeline::Track,
    ti: usize,
    si: usize,
    t: Seconds,
) -> Result<EditOp, EditError> {
    let Some(Segment::Transition(tr)) = track.segments.get(si) else {
        return Err(EditError::Transition);
    };
    let Some(Segment::Clip(left)) = si.checked_sub(1).and_then(|i| track.segments.get(i)) else {
        return Err(EditError::OverwriteBlend(tr.id));
    };
    let TransitionSource::Clip { asset, src_in, .. } = &tr.a else {
        return Err(EditError::OverwriteBlend(tr.id));
    };
    if left.asset != *asset || left.asset_out != *src_in {
        return Err(EditError::OverwriteBlend(tr.id));
    }
    let span = checked_source_span(left, t - track.start_of(si))
        .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let asset_out =
        checked_add(&left.asset_out, &span).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    Ok(EditOp::Replace {
        track: ti,
        index: si - 1,
        before: Segment::Clip(left.clone()),
        after: Segment::Clip(Clip {
            asset_out,
            ..left.clone()
        }),
    })
}

/// An overwrite ending inside a blend: the surviving right clip reclaims the
/// handle its `b` side read, so it starts at the paste's end. Mirrors
/// [`extend_left_through_blend`].
fn extend_right_through_blend(
    track: &crate::timeline::Track,
    ti: usize,
    si: usize,
    target: Seconds,
) -> Result<EditOp, EditError> {
    let Some(Segment::Transition(tr)) = track.segments.get(si) else {
        return Err(EditError::Transition);
    };
    let Some(Segment::Clip(right)) = track.segments.get(si + 1) else {
        return Err(EditError::OverwriteBlend(tr.id));
    };
    let TransitionSource::Clip { asset, src_out, .. } = &tr.b else {
        return Err(EditError::OverwriteBlend(tr.id));
    };
    if right.asset != *asset || right.asset_in != *src_out {
        return Err(EditError::OverwriteBlend(tr.id));
    }
    let end = track.start_of(si) + tr.dur;
    let rem = end - target;
    let span = checked_source_span(right, rem).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let asset_in =
        checked_sub(&right.asset_in, &span).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let mut after = Clip {
        asset_in,
        ..right.clone()
    };
    after.rebase_crop_keys(Seconds::from_integer(0) - rem)?;
    Ok(EditOp::Replace {
        track: ti,
        index: si + 1,
        before: Segment::Clip(right.clone()),
        after: Segment::Clip(after),
    })
}

/// Blends that merely touch the paste keep their span but must take their
/// near handle from the clip now beside them (the overwritten neighbour's old
/// handle is gone). A paste starting at a blend's far edge re-anchors its `b`;
/// one ending at a blend's start re-anchors its `a`.
fn reanchor_touching_blends(
    project: &Project,
    track: &crate::timeline::Track,
    ti: usize,
    si: usize,
    t: Seconds,
    target: Seconds,
    pasted: &Segment,
) -> Result<Vec<EditOp>, EditError> {
    let mut ops = Vec::new();
    if si > 0 && track.start_of(si) == t && matches!(track.segments[si - 1], Segment::Transition(_))
    {
        // A gap/transition payload cannot supply a blend handle: refuse
        // rather than leave the side pointing at overwritten material.
        let Segment::Clip(piece) = pasted else {
            return Err(EditError::Transition);
        };
        let blend = match &track.segments[si - 1] {
            Segment::Transition(tr) => tr,
            _ => unreachable!(),
        };
        let next = reanchor_pasted_blend(project, blend, false, piece)?;
        ops.push(EditOp::Replace {
            track: ti,
            index: si - 1,
            before: Segment::Transition(blend.clone()),
            after: Segment::Transition(next),
        });
    }
    if target < track.end()
        && let Some(ei) = track.index_at(target)
        && track.start_of(ei) == target
        && matches!(track.segments[ei], Segment::Transition(_))
    {
        let Segment::Clip(piece) = pasted else {
            return Err(EditError::Transition);
        };
        let blend = match &track.segments[ei] {
            Segment::Transition(tr) => tr,
            _ => unreachable!(),
        };
        let next = reanchor_pasted_blend(project, blend, true, piece)?;
        ops.push(EditOp::Replace {
            track: ti,
            index: ei,
            before: Segment::Transition(blend.clone()),
            after: Segment::Transition(next),
        });
    }
    Ok(ops)
}

/// The surviving right tail of a split adjustment layer; records the trim
/// note and advances key origins onto the paste end.
fn adjustment_tail(
    a: &crate::timeline::AdjustmentSegment,
    off: Seconds,
    id: u32,
    notes: &mut Vec<String>,
) -> Result<Segment, EditError> {
    if off > Seconds::from_integer(0) {
        notes.push(format!("trimmed adjustment #{}", a.id));
    }
    let mut tail = a.split_right_at(off)?;
    tail.id = id;
    Ok(Segment::Adjustment(tail))
}

/// What survives past a replace-paste: the straddled segment's tail, or a
/// blend-handle restore when the paste ends inside a transition.
#[allow(clippy::too_many_arguments)]
fn surviving_tail(
    project: &Project,
    track: &crate::timeline::Track,
    ti: usize,
    si: usize,
    left_ok: bool,
    straddle: Option<(usize, Seconds)>,
    target: Seconds,
    ids: &mut IdCursor<'_>,
    notes: &mut Vec<String>,
    blend_ops: &mut Vec<EditOp>,
) -> Result<Option<Segment>, EditError> {
    let Some((ei, off)) = straddle else {
        return Ok(None);
    };
    let rem = checked_sub(&track.segments[ei].duration(), &off)
        .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    if rem <= Seconds::from_integer(0) || at_least_a_frame(project, &rem).is_err() {
        return Ok(None);
    }
    Ok(match &track.segments[ei] {
        Segment::Transition(_) => {
            blend_ops.push(extend_right_through_blend(track, ti, ei, target)?);
            None
        }
        Segment::Gap(_) => Some(Segment::Gap(Gap { duration: rem })),
        Segment::Text(_) => return Err(EditError::TextSplit),
        Segment::Clip(c) => {
            let id = if ei == si && left_ok {
                ids.take()?
            } else {
                c.id
            };
            if off > Seconds::from_integer(0) {
                notes.push(format!("trimmed clip #{}", c.id));
            }
            let mut tail = c.split_right_at(off)?;
            tail.id = id;
            if ei == si && left_ok {
                tail.link = None;
            }
            Some(Segment::Clip(tail))
        }
        Segment::Adjustment(a) => {
            let id = if ei == si && left_ok {
                ids.take()?
            } else {
                a.id
            };
            Some(adjustment_tail(a, off, id, notes)?)
        }
        Segment::Sequence(n) => {
            let id = if ei == si && left_ok {
                ids.take()?
            } else {
                n.id
            };
            Some(nested_tail(n, off, id, notes)?)
        }
    })
}

/// The surviving right tail of a split nested segment; records the trim note.
fn nested_tail(
    n: &crate::timeline::NestedSequence,
    off: Seconds,
    id: u32,
    notes: &mut Vec<String>,
) -> Result<Segment, EditError> {
    if off > Seconds::from_integer(0) {
        notes.push(format!("trimmed nested sequence #{}", n.id));
    }
    let mut tail = n.split_right_at(off)?;
    tail.id = id;
    Ok(Segment::Sequence(tail))
}

/// Compose the left remainder, pasted piece and right remainder of a
/// replace-paste, folding adjacent gaps at the seams.
fn compose_pasted_pieces(
    seg: &Segment,
    left_ok: bool,
    left_len: Seconds,
    pasted: &Segment,
    right: Option<Segment>,
) -> Result<Vec<Segment>, EditError> {
    let mut pieces: Vec<Segment> = Vec::new();
    if left_ok {
        match seg {
            // The left neighbour was extended to the paste's start above; the
            // transition itself is replaced by the payload.
            Segment::Transition(_) => {}
            Segment::Gap(_) => pieces.push(Segment::Gap(Gap { duration: left_len })),
            Segment::Text(_) => return Err(EditError::TextSplit),
            Segment::Clip(c) => pieces.push(Segment::Clip(c.split_left_at(left_len)?)),
            Segment::Adjustment(a) => pieces.push(Segment::Adjustment(a.split_left_at(left_len))),
            Segment::Sequence(n) => pieces.push(Segment::Sequence(n.split_left_at(left_len)?)),
        }
    }
    pieces.push(pasted.clone());
    if let Some(r) = right {
        pieces.push(r);
    }
    Ok(coalesce_paste_gaps(pieces))
}

/// Fold adjacent Gap pieces a replace-paste composed at a boundary.
fn coalesce_paste_gaps(pieces: Vec<Segment>) -> Vec<Segment> {
    let mut merged: Vec<Segment> = Vec::with_capacity(pieces.len());
    for piece in pieces {
        if let Segment::Gap(g) = &piece
            && let Some(Segment::Gap(prev)) = merged.last_mut()
        {
            prev.duration += g.duration;
            continue;
        }
        merged.push(piece);
    }
    merged
}

/// `p` — replace-paste: drop the clipboard at the playhead, overwriting
/// whatever its span covers. Covered gaps vanish, wholly-covered clips
/// are removed, and a straddled follower is trimmed at its near edge;
/// past the track end the timeline simply grows. The pasted clip keeps
/// the yanked source range (splitting a clip hands the surviving right
/// half a fresh id). A yanked GAP pastes empty space of the same length.
pub fn paste_on(
    project: &Project,
    track: usize,
    snapshot: &Segment,
    playhead: f64,
) -> Result<Batch, EditError> {
    paste_on_mode(project, track, snapshot, playhead, false)
}

/// Wire `Paste.segment`: keep validated explicit payload ids (`0` allocates).
pub fn paste_on_explicit(
    project: &Project,
    track: usize,
    snapshot: &Segment,
    playhead: f64,
) -> Result<Batch, EditError> {
    paste_on_mode(project, track, snapshot, playhead, true)
}

fn paste_on_mode(
    project: &Project,
    track: usize,
    snapshot: &Segment,
    playhead: f64,
    explicit_ids: bool,
) -> Result<Batch, EditError> {
    // A transition is an edit at a cut, not material: an overwrite must not
    // create an orphan blend any more than a ripple paste may.
    if matches!(snapshot, Segment::Transition(_)) {
        return Err(EditError::PasteOrphanTransition);
    }
    let t = snap(project, playhead)?;
    let ti = track;
    let track = track_at(project, ti)?;
    // A gap pasted at the end of a gap extends it (replace: the covered
    // span is overwritten, followers do not shift).
    if let Segment::Gap(pg) = snapshot
        && let Some(batch) = extend_gap_ending_at(project, ti, playhead, pg.duration, false)?
    {
        return planned(project, ti, batch);
    }
    let dur = snapshot.duration();
    let mut ids = id_cursor(project, explicit_ids);
    let (pasted, _) = pasted_with_id(&mut ids, snapshot)?;

    if track.segments.is_empty() && t < Seconds::from_integer(0) {
        return Err(EditError::NoSegment);
    }
    // At/past the end (or an empty track): nothing to overwrite — append,
    // bridging the void with a gap when there's distance to cover.
    if track.segments.is_empty() || t >= track.end() {
        let batch = Batch {
            ops: append_at_end_with_blend(project, track, ti, t, pasted.clone())?,
            desc: format!("paste at {}", stamp(project, &t)),
            ..Batch::default()
        };
        return planned(project, ti, batch);
    }

    let si = track.index_at(t).ok_or(EditError::NoSegment)?;
    let seg = track.segments[si].clone();
    let left_len =
        checked_sub(&t, &track.start_of(si)).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    // A left remainder under one frame is treated as "at the edge" so it
    // can't strand a sub-frame sliver.
    let left_ok =
        left_len > Seconds::from_integer(0) && at_least_a_frame(project, &left_len).is_ok();
    let target = checked_add(&t, &dur).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;

    // How far the overwrite reaches (`remove_upto`): the straddled
    // segment containing the paste's end, or the whole tail when the
    // paste runs off the track.
    let mut notes: Vec<String> = Vec::new();
    // A paste ending exactly on a boundary straddles nothing: the next
    // segment survives whole (a blend must not become a gap). Only a target
    // strictly inside a segment needs its tail re-created.
    let (straddle, remove_upto) = overwrite_target(track, target)?;

    // Wholly-covered segments between the paste and the end boundary go
    // (the straddled segment is re-created as the right piece, so it has
    // its own note instead).
    let covered_upto = straddle.map(|(ei, _)| ei).unwrap_or(remove_upto);
    for segment in track.segments.iter().take(covered_upto).skip(si + 1) {
        notes.push(format!("replaced {}", segment_note(segment)));
    }

    let mut blend_ops: Vec<EditOp> = Vec::new();
    // A paste starting inside a blend: the left neighbour reclaims the
    // handle the blend read, so the uncovered part is picture, not black.
    if left_ok && matches!(seg, Segment::Transition(_)) {
        blend_ops.push(extend_left_through_blend(track, ti, si, t)?);
    }

    let right = surviving_tail(
        project,
        track,
        ti,
        si,
        left_ok,
        straddle,
        target,
        &mut ids,
        &mut notes,
        &mut blend_ops,
    )?;

    // Compose the replacement for [t, t+dur): left remainder, paste,
    // right remainder, coalescing gaps at the seams.
    let pieces = compose_pasted_pieces(&seg, left_ok, left_len, &pasted, right)?;

    blend_ops.extend(reanchor_touching_blends(
        project, track, ti, si, t, target, &pasted,
    )?);

    // Re-anchor before any index-shifting removal, then remove wholly-covered
    // followers (descending, so indices above `si` stay valid), then swap
    // `si` for the piece list.
    let mut ops: Vec<EditOp> = blend_ops;
    for k in (si + 1..remove_upto).rev() {
        ops.push(EditOp::Remove {
            track: ti,
            index: k,
            segment: track.segments[k].clone(),
        });
    }
    ops.extend(replace_with_many(ti, si, &seg, pieces));

    let mut desc = format!("paste at {}", stamp(project, &t));
    if !notes.is_empty() {
        desc += &format!(" ({})", notes.join(", "));
    }
    let batch = Batch {
        ops,
        desc,
        ..Batch::default()
    };
    planned(project, ti, batch)
}

/// Insert the clipboard immediately before an unsplit text segment: the
/// pasted payload gets a fresh id and the text keeps its own id and span.
fn paste_before_text(
    ids: &mut IdCursor<'_>,
    snapshot: &Segment,
    text: &Segment,
) -> Result<(Vec<Segment>, Option<u32>), EditError> {
    let (pasted, payload_id) = pasted_with_id(ids, snapshot)?;
    Ok((vec![pasted, text.clone()], payload_id))
}

/// Split an adjustment layer around a ripple paste at `head_len`, returning
/// the pieces and the pasted id; the right half keeps the original id only
/// when no left piece was kept.
fn split_adjustment_for_paste(
    project: &Project,
    a: &crate::timeline::AdjustmentSegment,
    t: Seconds,
    seg_start: Seconds,
    snapshot: &Segment,
    ids: &mut IdCursor<'_>,
) -> Result<(Vec<Segment>, Option<u32>), EditError> {
    let head_len = checked_sub(&t, &seg_start).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let (head_ok, tail_ok) = split_sides(project, a.duration, head_len);
    let mut pieces = Vec::new();
    if head_ok {
        pieces.push(Segment::Adjustment(a.split_left_at(head_len)));
    }
    let (pasted, payload_id) = pasted_with_id(ids, snapshot)?;
    pieces.push(pasted);
    if tail_ok {
        let id = if head_ok { ids.take()? } else { a.id };
        let mut tail = a.split_right_at(head_len)?;
        tail.id = id;
        pieces.push(Segment::Adjustment(tail));
    }
    Ok((pieces, payload_id))
}

fn append_ripple_at_end(
    project: &Project,
    track: &crate::timeline::Track,
    ti: usize,
    snapshot: &Segment,
    t: Seconds,
    explicit_ids: bool,
) -> Result<Batch, EditError> {
    let mut ids = id_cursor(project, explicit_ids);
    let (pasted, payload_id) = pasted_with_id(&mut ids, snapshot)?;
    let batch = Batch {
        ops: append_at_end_with_blend(project, track, ti, t, pasted)?,
        desc: format!(
            "ripple paste at {} — {}",
            stamp(project, &t),
            inserted_label(snapshot, payload_id)
        ),
        ..Batch::default()
    };
    planned(project, ti, batch)
}

/// Split a nested-sequence segment around a ripple paste at `head_len`,
/// returning the pieces and the pasted id; the right half keeps the original
/// id only when no left piece was kept.
fn split_nested_for_paste(
    project: &Project,
    n: &crate::timeline::NestedSequence,
    t: Seconds,
    seg_start: Seconds,
    snapshot: &Segment,
    ids: &mut IdCursor<'_>,
) -> Result<(Vec<Segment>, Option<u32>), EditError> {
    let head_len = checked_sub(&t, &seg_start).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let dur = n
        .checked_duration()
        .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let (head_ok, tail_ok) = split_sides(project, dur, head_len);
    let mut pieces = Vec::new();
    if head_ok {
        pieces.push(Segment::Sequence(n.split_left_at(head_len)?));
    }
    let (pasted, payload_id) = pasted_with_id(ids, snapshot)?;
    pieces.push(pasted);
    if tail_ok {
        let id = if head_ok { ids.take()? } else { n.id };
        let mut tail = n.split_right_at(head_len)?;
        tail.id = id;
        pieces.push(Segment::Sequence(tail));
    }
    Ok((pieces, payload_id))
}

/// `P` — ripple paste: insert the clipboard at the playhead, splitting
/// whatever is there (clip or gap) and growing the timeline by the
/// payload's duration. A clipboard gap inserts empty space; a clipboard
/// clip inserts the clip. At a cut the insert lands before the clip
/// starting there.
pub fn paste_ripple_on(
    project: &Project,
    track: usize,
    snapshot: &Segment,
    playhead: f64,
) -> Result<Batch, EditError> {
    paste_ripple_on_mode(project, track, snapshot, playhead, false)
}

/// Wire `Paste.segment` ripple form: keep validated explicit payload ids.
pub fn paste_ripple_on_explicit(
    project: &Project,
    track: usize,
    snapshot: &Segment,
    playhead: f64,
) -> Result<Batch, EditError> {
    paste_ripple_on_mode(project, track, snapshot, playhead, true)
}

fn paste_ripple_on_mode(
    project: &Project,
    track: usize,
    snapshot: &Segment,
    playhead: f64,
    explicit_ids: bool,
) -> Result<Batch, EditError> {
    // A transition is an edit at a cut, not material: copied on its own it
    // would be an orphan blend whose source sides point at clips it is not
    // adjacent to.
    if matches!(snapshot, Segment::Transition(_)) {
        return Err(EditError::PasteOrphanTransition);
    }
    let t = snap(project, playhead)?;
    let ti = track;
    let track = track_at(project, ti)?;
    // A gap pasted at the end of a gap extends it and pushes followers
    // right, rather than making a second adjacent gap segment.
    if let Segment::Gap(pg) = snapshot
        && let Some(batch) = extend_gap_ending_at(project, ti, playhead, pg.duration, true)?
    {
        return planned(project, ti, batch);
    }
    // At or past the track end: the void becomes a gap (coalesced with the
    // payload when it is itself a gap), then the payload lands on the playhead.
    if t >= track.end() {
        return append_ripple_at_end(project, track, ti, snapshot, t, explicit_ids);
    }
    let si = track.index_at(t).ok_or(EditError::NoSegment)?;
    let seg = track.segments[si].clone();
    let seg_start = track.start_of(si);

    // A gap pasted into a gap just lengthens it.
    if let (Segment::Gap(g), Segment::Gap(pg)) = (&seg, snapshot) {
        let grown = checked_add(&g.duration, &pg.duration)
            .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
        let batch = Batch {
            ops: replace_with_many(ti, si, &seg, vec![Segment::Gap(Gap { duration: grown })]),
            desc: format!("ripple paste at {} — gap inserted", stamp(project, &t)),
            ..Batch::default()
        };
        return planned(project, ti, batch);
    }

    // The containing segment splits at t; the paste rides between the
    // pieces. Inserting shifts every follower automatically.
    let mut ids = id_cursor(project, explicit_ids);
    let (pieces, payload_id) = match &seg {
        // A transition owns its neighbours' trimmed spans and can't be split,
        // so an insert at/over one is refused (as `_` does) rather than
        // consuming it — a ripple paste would have to cut it in two.
        Segment::Transition(_) => return Err(EditError::Transition),
        Segment::Text(_) | Segment::Sequence(_) if t == seg_start => {
            paste_before_text(&mut ids, snapshot, &seg)?
        }
        Segment::Text(_) => return Err(EditError::TextSplit),
        Segment::Clip(c) => {
            let head_len =
                checked_sub(&t, &seg_start).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            let (head_ok, tail_ok) = split_sides(project, c.duration(), head_len);
            let mut pieces = Vec::new();
            if head_ok {
                pieces.push(Segment::Clip(c.split_left_at(head_len)?));
            }
            let (pasted, payload_id) = pasted_with_id(&mut ids, snapshot)?;
            pieces.push(pasted);
            if tail_ok {
                // The right half is a new clip on a split, or keeps the
                // original's identity on an insert-before.
                let id = if head_ok { ids.take()? } else { c.id };
                let mut tail = c.split_right_at(head_len)?;
                tail.id = id;
                tail.link = if head_ok { None } else { tail.link };
                pieces.push(Segment::Clip(tail));
            }
            (pieces, payload_id)
        }
        Segment::Adjustment(a) => {
            split_adjustment_for_paste(project, a, t, seg_start, snapshot, &mut ids)?
        }
        Segment::Sequence(n) => {
            split_nested_for_paste(project, n, t, seg_start, snapshot, &mut ids)?
        }
        Segment::Gap(g) => {
            // Guard the remainders like `paste_on` does: an off-grid gap start
            // could otherwise strand a sub-frame sliver.
            let mut pieces = Vec::new();
            let head =
                checked_sub(&t, &seg_start).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            let tail =
                checked_sub(&g.duration, &head).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            if head > Seconds::from_integer(0) && at_least_a_frame(project, &head).is_ok() {
                pieces.push(Segment::Gap(Gap { duration: head }));
            }
            let (pasted, payload_id) = pasted_with_id(&mut ids, snapshot)?;
            pieces.push(pasted);
            if tail > Seconds::from_integer(0) && at_least_a_frame(project, &tail).is_ok() {
                pieces.push(Segment::Gap(Gap { duration: tail }));
            }
            (pieces, payload_id)
        }
    };
    // A blend ending exactly at the insert takes its right handle from the
    // newly inserted piece, exactly like an overwrite ending there. A gap
    // cannot supply a handle, so refuse instead of leaving the `b` stale.
    let mut ops: Vec<EditOp> = Vec::new();
    if si > 0 && track.start_of(si) == t && matches!(track.segments[si - 1], Segment::Transition(_))
    {
        let Segment::Clip(piece) = &pieces[0] else {
            return Err(EditError::Transition);
        };
        let blend = match &track.segments[si - 1] {
            Segment::Transition(tr) => tr,
            _ => unreachable!(),
        };
        let next = reanchor_pasted_blend(project, blend, false, piece)?;
        ops.push(EditOp::Replace {
            track: ti,
            index: si - 1,
            before: Segment::Transition(blend.clone()),
            after: Segment::Transition(next),
        });
    }
    ops.extend(replace_with_many(ti, si, &seg, pieces));
    let batch = Batch {
        ops,
        desc: format!(
            "ripple paste at {} — {}",
            stamp(project, &t),
            inserted_label(snapshot, payload_id)
        ),
        ..Batch::default()
    };
    planned(project, ti, batch)
}
