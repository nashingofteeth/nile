//! Transitions: adding a blend, retiming it, and the edge algebra a trim or
//! an extend needs to keep its two sides contiguous.
//!
//! A blend is part of both neighbours — the model and the pitfalls doc are in
//! docs/pitfalls/transitions.md. This module owns the operations; the trim
//! and extend modules call `move_blend_edge` / `shift_blend_side`.

use crate::project::Project;
use crate::time::{
    Seconds, checked_add, checked_div, checked_frames_to_seconds, checked_mul, checked_sub,
    format_seconds,
};
use crate::timeline::{
    Clip, Effect, MAX_TIMELINE_SECONDS, Segment, Track, TrackKind, Transition, TransitionKind,
    TransitionSource, checked_offset_of_source, checked_source_span as checked_timeline_span,
};

use super::util::{
    at_least_a_frame, checked_source_span, snap, stamp, track_at, video_track_index,
};
use super::{Batch, EditError, EditOp, planned};

/// Add a transition at a boundary on the first video track. Wrapper over
/// [`add_transition_on`] for single-track callers.
pub fn add_transition(
    project: &Project,
    playhead: f64,
    kind: TransitionKind,
    dur: Seconds,
) -> Result<Batch, EditError> {
    add_transition_on(project, video_track_index(project)?, playhead, kind, dur)
}

/// Add a transition at a boundary on video `track` (the playhead, snapped to
/// the frame grid). Each **clip** side gives up `dur` of timeline span — the
/// left's tail, the right's head — and the transition occupies `dur`, so a
/// clip↔clip seam shortens the timeline by `dur` while a clip↔black seam
/// leaves it unchanged (the fade sits inside the clip). A side that is a
/// gap or the timeline edge contributes black; at least one side must be a
/// clip. The transition owns the two trimmed-away source spans.
pub fn add_transition_on(
    project: &Project,
    track: usize,
    playhead: f64,
    kind: TransitionKind,
    dur: Seconds,
) -> Result<Batch, EditError> {
    let fps = project.fps.ok_or(EditError::NoFps)?;
    let t = snap(project, playhead)?;
    let tr = track_at(project, track)?;

    // A transition renders as video (`xfade`); on an audio track the export
    // graph would carry a filter it can't apply, so refuse rather than emit a
    // broken graph (the model must not hold what export can't render).
    if tr.kind != TrackKind::Video {
        return Err(EditError::TransitionsNeedVideo);
    }

    // Whole frames, at least one.
    let frames = checked_mul(&dur, &fps)
        .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?
        .round()
        .to_integer();
    if frames < 1 {
        return Err(EditError::TooShort);
    }
    let dur =
        checked_frames_to_seconds(frames, fps).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;

    // The seam must be a boundary: the segment starting at `t` (or the
    // timeline end) and the one ending at `t` (or the start).
    let right = tr.index_at(t);
    match right {
        Some(si) if tr.start_of(si) != t => {
            return Err(EditError::NothingToTrim(stamp(project, &t)));
        }
        None if t != tr.end() => return Err(EditError::NoSegment),
        _ => {}
    }
    let (left_i, right_i) = match right {
        Some(si) => (si.checked_sub(1), Some(si)),
        None => (tr.segments.len().checked_sub(1), None),
    };

    let mut ops: Vec<EditOp> = Vec::new();
    let mut clip_sides = 0usize;
    // A clip consumed whole becomes a transition-only span: there is no
    // clip segment left to trim, so the transition replaces it. Only an
    // edge against black may do this — a clip↔clip seam still needs one
    // visible frame on each side.
    let mut replace_at: Option<usize> = None;
    let left_black = !matches!(
        left_i.and_then(|i| tr.segments.get(i)),
        Some(Segment::Clip(_))
    );
    let right_black = !matches!(
        right_i.and_then(|i| tr.segments.get(i)),
        Some(Segment::Clip(_))
    );
    // A clip already fading at its far edge cannot also be consumed whole:
    // that would leave two adjacent transition-only spans with no clip
    // between them. Treat it like a clip seam and keep one visible frame.
    let left_far_blend = left_i
        .is_some_and(|i| i > 0 && matches!(tr.segments.get(i - 1), Some(Segment::Transition(_))));
    let right_far_blend =
        right_i.is_some_and(|i| matches!(tr.segments.get(i + 1), Some(Segment::Transition(_))));

    // The left side: a clip's tail is trimmed into the transition.
    let left = plan_transition_side(
        project,
        track,
        &tr.segments,
        left_i,
        dur,
        right_black && !left_far_blend,
        true,
    )?;
    let a = left.source;
    ops.extend(left.ops);
    if left.replace_at.is_some() {
        replace_at = left.replace_at;
    }
    if left.clip {
        clip_sides += 1;
    }

    // The right side: a clip's head is trimmed into the transition.
    let right = plan_transition_side(
        project,
        track,
        &tr.segments,
        right_i,
        dur,
        left_black && !right_far_blend,
        false,
    )?;
    let b = right.source;
    ops.extend(right.ops);
    if right.replace_at.is_some() {
        replace_at = right.replace_at;
    }
    if right.clip {
        clip_sides += 1;
    }

    if clip_sides == 0 {
        return Err(EditError::NoClip); // black↔black is meaningless
    }

    let transition = Segment::Transition(Transition {
        id: project.next_clip_id()?,
        dur,
        kind,
        a,
        b,
    });
    if let Some(index) = replace_at {
        ops.push(EditOp::Replace {
            track,
            index,
            before: tr.segments[index].clone(),
            after: transition,
        });
    } else {
        ops.push(EditOp::Insert {
            track,
            index: left_i.map(|i| i + 1).unwrap_or(0),
            segment: transition,
        });
    }
    let what = transition_kind_desc(kind);
    let batch = Batch {
        ops,
        desc: format!("transition ({what}) at {}", stamp(project, &t)),
        ..Batch::default()
    };
    planned(project, track, batch)
}

/// One clip side of a new blend: its source span plus the trim op that
/// shortens the neighbour (or the index to replace when the whole clip is
/// consumed).
struct SidePlan {
    source: TransitionSource,
    ops: Vec<EditOp>,
    replace_at: Option<usize>,
    clip: bool,
}

/// Trim one side of the seam into a new blend. `left` picks the tail or the
/// head. `can_consume` allows an edge against black to hand the whole clip to
/// the fade; a clip↔clip seam keeps one visible frame on each side.
fn plan_transition_side(
    project: &Project,
    track: usize,
    segs: &[Segment],
    index: Option<usize>,
    dur: Seconds,
    can_consume: bool,
    left: bool,
) -> Result<SidePlan, EditError> {
    let mut plan = SidePlan {
        source: TransitionSource::Black,
        ops: Vec::new(),
        replace_at: None,
        clip: false,
    };
    let Some(i) = index else {
        return Ok(plan);
    };
    let c = match &segs[i] {
        Segment::Transition(_) => return Err(EditError::Transition),
        Segment::Text(_) => return Err(EditError::TextTransition),
        Segment::Adjustment(_) => return Err(EditError::AdjustmentTransition),
        Segment::Sequence(_) => return Err(EditError::NestedTransition),
        Segment::Gap(_) => return Ok(plan),
        Segment::Clip(c) => c,
    };
    if c.effects.iter().any(Effect::is_keyed) {
        return Err(EditError::KeyedCropTransition(c.id));
    }
    let cdur = c
        .checked_duration()
        .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let rem = checked_sub(&cdur, &dur).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    if rem == Seconds::from_integer(0)
        && can_consume
        && let Some(link) = c.link
    {
        return Err(EditError::LinkGroup(
            link.get(),
            format!("a transition can't consume linked clip #{} whole", c.id),
        ));
    }
    let full = rem == Seconds::from_integer(0) && can_consume;
    if !full {
        at_least_a_frame(project, &rem)?;
    }
    let span = if full {
        checked_sub(&c.asset_out, &c.asset_in).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?
    } else {
        checked_source_span(c, dur).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?
    };
    if left {
        let new_out =
            checked_sub(&c.asset_out, &span).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
        plan.source = TransitionSource::Clip {
            asset: c.asset,
            src_in: new_out,
            src_out: c.asset_out,
            effects: c.effects.clone(),
            owner: full.then_some(c.id),
        };
        if full {
            // The whole clip is the blend; its segment goes away and the
            // transition takes its place (the span is unchanged).
            plan.replace_at = Some(i);
        } else {
            plan.ops.push(EditOp::Replace {
                track,
                index: i,
                before: segs[i].clone(),
                after: Segment::Clip(Clip {
                    asset_out: new_out,
                    ..c.clone()
                }),
            });
        }
    } else {
        let new_in =
            checked_add(&c.asset_in, &span).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
        plan.source = TransitionSource::Clip {
            asset: c.asset,
            src_in: c.asset_in,
            src_out: new_in,
            effects: c.effects.clone(),
            owner: full.then_some(c.id),
        };
        if full {
            plan.replace_at = Some(i);
        } else {
            plan.ops.push(EditOp::Replace {
                track,
                index: i,
                before: segs[i].clone(),
                after: Segment::Clip(Clip {
                    asset_in: new_in,
                    ..c.clone()
                }),
            });
        }
    }
    plan.clip = true;
    Ok(plan)
}

/// The segment index a blend lookup should start from. `index_at` is
/// half-open, so a trailing blend's far edge is the timeline end where it
/// finds no segment; the last segment is still that blend's far side.
fn blend_index_at(tr: &Track, t: Seconds) -> Option<usize> {
    if let Some(si) = tr.index_at(t) {
        return Some(si);
    }
    if t == tr.end() && matches!(tr.segments.last(), Some(Segment::Transition(_))) {
        tr.segments.len().checked_sub(1)
    } else {
        None
    }
}

/// A fade may consume a clip whole (`add_transition`): the transition then
/// owns the entire clip and **no clip segment remains** on its clip side's
/// outer edge. There is no clip left to hand a trim/retime handle back to, so
/// callers refuse with [`EditError::TransitionOnlySpan`] (or, for `dd`,
/// restore the side as a clip).
pub(super) fn transition_only_span(tr: &Track, si: usize) -> bool {
    let Some(Segment::Transition(t)) = tr.segments.get(si) else {
        return false;
    };
    // A normal blend keeps its clip adjacent on the clip side; a consumed
    // clip leaves a gap, another transition or the track edge there.
    t.is_transition_only(
        si.checked_sub(1).and_then(|i| tr.segments.get(i)),
        tr.segments.get(si + 1),
    )
}

/// The transition containing `at` on the first video track. Wrapper over
/// [`transition_at_on`] for single-track callers.
pub fn transition_at(
    project: &Project,
    at: f64,
) -> Result<Option<(usize, Transition, Seconds)>, EditError> {
    transition_at_on(project, video_track_index(project)?, at)
}

/// The transition containing `at` on `track`: its segment index, a clone,
/// and its start. `None` when the position is not inside a blend.
pub fn transition_at_on(
    project: &Project,
    track: usize,
    at: f64,
) -> Result<Option<(usize, Transition, Seconds)>, EditError> {
    let t = snap(project, at)?;
    let tr = track_at(project, track)?;
    let Some(mut si) = blend_index_at(tr, t) else {
        return Ok(None);
    };
    if !matches!(tr.segments[si], Segment::Transition(_)) {
        // The original cut is the blend's far edge; accept it too.
        if si > 0 && tr.start_of(si) == t && matches!(tr.segments[si - 1], Segment::Transition(_)) {
            si -= 1;
        } else {
            return Ok(None);
        }
    }
    match &tr.segments[si] {
        Segment::Transition(tt) => Ok(Some((si, tt.clone(), tr.start_of(si)))),
        _ => Ok(None),
    }
}

/// The source in/out cuts for a transition side scaled by `factor`, checked
/// for overflow. Both values are returned so either side arm can take the one
/// it keeps.
fn retime_side_cuts(
    src_in: Seconds,
    src_out: Seconds,
    factor: Seconds,
) -> Result<(Seconds, Seconds), EditError> {
    let span = checked_sub(&src_out, &src_in).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let cut = checked_mul(&span, &factor).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let new_in = checked_sub(&src_out, &cut).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let new_out = checked_add(&src_in, &cut).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    Ok((new_in, new_out))
}

/// Replace a neighbour clip with a new out-point for a retimed blend side.
fn retimed_tail_op(track: usize, index: usize, clip: &Clip, new_out: Seconds) -> EditOp {
    EditOp::Replace {
        track,
        index,
        before: Segment::Clip(clip.clone()),
        after: Segment::Clip(Clip {
            asset_out: new_out,
            ..clip.clone()
        }),
    }
}

/// Replace a neighbour clip with a new in-point for a retimed blend side.
fn retimed_head_op(track: usize, index: usize, clip: &Clip, new_in: Seconds) -> EditOp {
    EditOp::Replace {
        track,
        index,
        before: Segment::Clip(clip.clone()),
        after: Segment::Clip(Clip {
            asset_in: new_in,
            ..clip.clone()
        }),
    }
}

/// One short label for a transition kind in notices and undo descriptions.
fn transition_kind_desc(kind: TransitionKind) -> String {
    match kind {
        TransitionKind::Dissolve => "dissolve".to_string(),
        TransitionKind::FadeBlack => "fade black".to_string(),
        TransitionKind::Dip { color } => format!("dip #{}", color.hex()),
    }
}

/// Plan the outgoing (left) side of a transition retime: scale its source
/// span by `factor` and return the replacement tail op for its neighbour clip.
fn retime_outgoing_side(
    project: &Project,
    track: usize,
    tr: &Track,
    si: usize,
    trans: &Transition,
    factor: Seconds,
) -> Result<(TransitionSource, Option<EditOp>), EditError> {
    match &trans.a {
        TransitionSource::Black => Ok((TransitionSource::Black, None)),
        TransitionSource::Clip {
            asset,
            src_in,
            src_out,
            effects,
            owner,
        } => {
            let Some(Segment::Clip(c)) = si.checked_sub(1).and_then(|i| tr.segments.get(i)) else {
                return Err(EditError::NoClipSide);
            };
            if c.asset != *asset || c.asset_out != *src_in {
                return Err(EditError::NoClipSide);
            }
            let (new_in, _) = retime_side_cuts(*src_in, *src_out, factor)?;
            if new_in < c.asset_in {
                return Err(EditError::BlendNoHandle {
                    id: trans.id,
                    detail: format!("clip #{} has no more tail", c.id),
                });
            }
            let left = checked_offset_of_source(c.asset_in, c.speed, new_in)
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            if at_least_a_frame(project, &left).is_err() {
                return Err(EditError::BlendNoHandle {
                    id: trans.id,
                    detail: format!("clip #{} would be under a frame", c.id),
                });
            }
            Ok((
                TransitionSource::Clip {
                    asset: *asset,
                    src_in: new_in,
                    src_out: *src_out,
                    effects: effects.clone(),
                    owner: *owner,
                },
                Some(retimed_tail_op(track, si - 1, c, new_in)),
            ))
        }
    }
}

/// Plan the incoming (right) side of a transition retime: scale its source
/// span by `factor` and return the replacement head op for its neighbour clip.
fn retime_incoming_side(
    project: &Project,
    track: usize,
    tr: &Track,
    si: usize,
    trans: &Transition,
    factor: Seconds,
) -> Result<(TransitionSource, Option<EditOp>), EditError> {
    match &trans.b {
        TransitionSource::Black => Ok((TransitionSource::Black, None)),
        TransitionSource::Clip {
            asset,
            src_in,
            src_out,
            effects,
            owner,
        } => {
            let Some(Segment::Clip(c)) = tr.segments.get(si + 1) else {
                return Err(EditError::NoClipSide);
            };
            if c.asset != *asset || c.asset_in != *src_out {
                return Err(EditError::NoClipSide);
            }
            let (_, new_out) = retime_side_cuts(*src_in, *src_out, factor)?;
            if new_out > c.asset_out {
                return Err(EditError::BlendNoHandle {
                    id: trans.id,
                    detail: format!("clip #{} has no more head", c.id),
                });
            }
            let right = checked_offset_of_source(new_out, c.speed, c.asset_out)
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            if at_least_a_frame(project, &right).is_err() {
                return Err(EditError::BlendNoHandle {
                    id: trans.id,
                    detail: format!("clip #{} would be under a frame", c.id),
                });
            }
            Ok((
                TransitionSource::Clip {
                    asset: *asset,
                    src_in: *src_in,
                    src_out: new_out,
                    effects: effects.clone(),
                    owner: *owner,
                },
                Some(retimed_head_op(track, si + 1, c, new_out)),
            ))
        }
    }
}

/// Edit an existing transition in place: change its kind when `kind` is
/// `Some` (a `None` keeps the current kind), and optionally resize it to `dur`
/// when `Some` (a `None` keeps the current length). All changes are one batch
/// and one undo entry: the blend id, both sides (rates, effects and owners)
/// are preserved, and a retime still adjusts the neighbouring clips' handles.
/// `None` when neither the kind nor the length would change.
pub fn edit_transition_on(
    project: &Project,
    track: usize,
    at: f64,
    kind: Option<TransitionKind>,
    dur: Option<Seconds>,
) -> Result<Option<Batch>, EditError> {
    let t = snap(project, at)?;
    let tr = track_at(project, track)?;
    if tr.kind != TrackKind::Video {
        return Err(EditError::TransitionsNeedVideo);
    }
    let Some((si, trans, _start)) = transition_at_on(project, track, at)? else {
        return Err(EditError::NoTransition(stamp(project, &t)));
    };
    let new_kind = kind.unwrap_or(trans.kind);
    let kind_changed = new_kind != trans.kind;
    let mut new_dur = trans.dur;
    let mut retime_frames: Option<i64> = None;
    if let Some(dur) = dur {
        let fps = project.fps.ok_or(EditError::NoFps)?;
        let frames = checked_mul(&dur, &fps)
            .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?
            .round()
            .to_integer();
        if frames < 1 {
            return Err(EditError::TooShort);
        }
        let resolved = checked_frames_to_seconds(frames, fps)
            .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
        if resolved > Seconds::from_integer(MAX_TIMELINE_SECONDS) {
            return Err(EditError::TooLong(MAX_TIMELINE_SECONDS));
        }
        if resolved != trans.dur {
            new_dur = resolved;
            retime_frames = Some(frames);
        }
    }
    if !kind_changed && retime_frames.is_none() {
        return Ok(None);
    }
    let (a, b, a_op, b_op) = if retime_frames.is_some() {
        // The clip was consumed whole: there is no clip segment to scale the
        // sides against, so the misleading `NoClipSide` is replaced by a rule
        // the user can act on (undo the fade, or lift the span).
        if transition_only_span(tr, si) {
            return Err(EditError::TransitionOnlySpan);
        }
        let factor =
            checked_div(&new_dur, &trans.dur).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
        let (a, a_op) = retime_outgoing_side(project, track, tr, si, &trans, factor)?;
        let (b, b_op) = retime_incoming_side(project, track, tr, si, &trans, factor)?;
        (a, b, a_op, b_op)
    } else {
        (trans.a.clone(), trans.b.clone(), None, None)
    };
    let mut ops: Vec<EditOp> = Vec::new();
    ops.extend(a_op);
    ops.push(EditOp::Replace {
        track,
        index: si,
        before: Segment::Transition(trans.clone()),
        after: Segment::Transition(Transition {
            id: trans.id,
            dur: new_dur,
            kind: new_kind,
            a,
            b,
        }),
    });
    ops.extend(b_op);
    if retime_frames.is_some() {
        retime_within_limit(tr, &trans, new_dur)?;
    }
    let desc = match (kind_changed, retime_frames) {
        (true, Some(frames)) => format!(
            "retime transition #{} to {frames} frames ({})",
            trans.id,
            transition_kind_desc(new_kind)
        ),
        (false, Some(frames)) => format!("retime transition #{} to {frames} frames", trans.id),
        (true, None) => format!(
            "change transition #{} to {}",
            trans.id,
            transition_kind_desc(new_kind)
        ),
        (false, None) => unreachable!("checked unchanged above"),
    };
    let batch = Batch {
        ops,
        desc,
        ..Batch::default()
    };
    planned(project, track, batch).map(Some)
}

/// Resize an existing transition to `dur`, keeping each clip side's rate and
/// its kind. Wrapper over [`edit_transition_on`] for retime-only callers.
pub fn retime_transition_on(
    project: &Project,
    track: usize,
    at: f64,
    dur: Seconds,
) -> Result<Option<Batch>, EditError> {
    edit_transition_on(project, track, at, None, Some(dur))
}

/// Change an existing transition's kind in place without touching its length,
/// sides, rates, effects or owners. `None` when the kind is already `kind`.
pub fn set_transition_kind_on(
    project: &Project,
    track: usize,
    at: f64,
    kind: TransitionKind,
) -> Result<Option<Batch>, EditError> {
    edit_transition_on(project, track, at, Some(kind), None)
}

/// Each clip side gives/gets `delta` of visible time; the blend gives it back,
/// so two clip sides change the total by `-delta` and a fade's one clip side
/// leaves it alone. A grow past the timeline limit is refused up front.
fn retime_within_limit(tr: &Track, trans: &Transition, new_dur: Seconds) -> Result<(), EditError> {
    let delta =
        checked_sub(&new_dur, &trans.dur).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let clip_sides = i64::from(matches!(trans.a, TransitionSource::Clip { .. }))
        + i64::from(matches!(trans.b, TransitionSource::Clip { .. }));
    let scaled = checked_mul(&delta, &Seconds::from_integer(clip_sides))
        .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let total_delta =
        checked_sub(&delta, &scaled).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let end = checked_add(
        &tr.checked_end()
            .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?,
        &total_delta,
    )
    .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    if end > Seconds::from_integer(MAX_TIMELINE_SECONDS) {
        return Err(EditError::TooLong(MAX_TIMELINE_SECONDS));
    }
    Ok(())
}

/// Is a transition the segment whose span *ends* at `t`? A blend is part of
/// both neighbours, so its edge is not the neighbour's edge for the collapse
/// rule — `o`/`O` there must not delete the following clip.
pub(super) fn blend_ends_at(track: &Track, t: Seconds) -> bool {
    let mut acc = Seconds::from_integer(0);
    for s in &track.segments {
        acc += s.duration();
        if acc == t && matches!(s, Segment::Transition(_)) {
            return true;
        }
    }
    false
}

/// …or *starts* at `t` (`i`/`I` there must not delete the preceding clip).
pub(super) fn blend_starts_at(track: &Track, t: Seconds) -> bool {
    matches!(
        track.index_at(t),
        Some(i)
            if matches!(track.segments[i], Segment::Transition(_))
                && track.start_of(i) == t
    )
}

/// Where a straddled segment sits when its reconciling op applies
/// (`index`), and what it looked like before any removals (`seg` at
/// `start`). Removals ahead of it may have shifted it from its pre-state
/// position, so the two are tracked separately.
pub(super) struct Straddle {
    pub(super) index: usize,
    pub(super) start: Seconds,
    pub(super) seg: Segment,
}

/// One clip side's rate for a blend of `dur`, with black distinguished from a
/// clip side whose span or rate overflow. A hostile clip side returns the
/// typed refusal instead of letting `Ratio` panic or wrap; black simply has
/// no rate to carry.
fn clip_side_rate(side: &TransitionSource, dur: Seconds) -> Result<Option<Seconds>, EditError> {
    if matches!(side, TransitionSource::Black) {
        return Ok(None);
    }
    side.checked_rate(dur)
        .map(Some)
        .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))
}

/// The blend after one edge moves to `[new_start, new_end)`. `dur` follows the
/// new span and each clip side keeps its own rate (`span / dur`), so the
/// crossfade stays whole at the neighbours' speed instead of playing faster —
/// `left` says which edge moved, which is which side's outer source stays put.
/// A black side has no span to adjust.
pub(super) fn move_blend_edge(
    tr: &Transition,
    start: Seconds,
    new_start: Seconds,
    new_end: Seconds,
    left: bool,
) -> Result<Transition, EditError> {
    let dur = checked_sub(&new_end, &new_start).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let start_shift =
        checked_sub(&new_start, &start).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let a_rate = clip_side_rate(&tr.a, tr.dur)?;
    let b_rate = clip_side_rate(&tr.b, tr.dur)?;
    let a = match (tr.a.clone(), a_rate) {
        (
            TransitionSource::Clip {
                asset,
                src_in,
                src_out,
                effects,
                owner,
            },
            Some(rate),
        ) => {
            let mut moved_in = src_in;
            let mut moved_out = src_out;
            if left {
                let shift = checked_timeline_span(start_shift, rate)
                    .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
                moved_in =
                    checked_add(&src_in, &shift).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            } else {
                let span = checked_timeline_span(dur, rate)
                    .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
                moved_out =
                    checked_add(&src_in, &span).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            }
            TransitionSource::Clip {
                asset,
                src_in: moved_in,
                src_out: moved_out,
                effects,
                owner,
            }
        }
        (side, _) => side,
    };
    let b = match (tr.b.clone(), b_rate) {
        (
            TransitionSource::Clip {
                asset,
                src_in,
                src_out,
                effects,
                owner,
            },
            Some(rate),
        ) => {
            let span =
                checked_timeline_span(dur, rate).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            let (moved_in, moved_out) = if left {
                (
                    checked_sub(&src_out, &span).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?,
                    src_out,
                )
            } else {
                (
                    src_in,
                    checked_add(&src_in, &span).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?,
                )
            };
            TransitionSource::Clip {
                asset,
                src_in: moved_in,
                src_out: moved_out,
                effects,
                owner,
            }
        }
        (side, _) => side,
    };
    Ok(Transition {
        dur,
        a,
        b,
        ..tr.clone()
    })
}

/// Every clip side of `blend` must still fit inside its asset. Growing a blend
/// takes handle material off a neighbour (a following clip needs pre-roll
/// before its in-point, a preceding one post-roll after its out), and that
/// handle may not exist — which is exactly why the trim used to leave a gap
/// instead of handing the material to the transition.
pub(super) fn ensure_blend_fits(project: &Project, blend: &Transition) -> Result<(), EditError> {
    for side in [&blend.a, &blend.b] {
        let TransitionSource::Clip {
            asset,
            src_in,
            src_out,
            ..
        } = side
        else {
            continue;
        };
        let Some(asset) = project.asset(*asset) else {
            continue;
        };
        let Some(duration) = asset.duration() else {
            continue;
        };
        let name = asset
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| asset.path.display().to_string());
        let span = side
            .checked_span()
            .map(|span| format_seconds(&span))
            .unwrap_or_else(|| "an unrepresentable span".to_string());
        let zero = Seconds::from_integer(0);
        if *src_in < zero {
            return Err(EditError::BlendNoHandle {
                id: blend.id,
                detail: format!(
                    "{name} has only {} of material before its in-point — the blend needs {span}",
                    format_seconds(src_out)
                ),
            });
        }
        if *src_out > duration {
            let after = checked_sub(&duration, src_in)
                .map(|left| format_seconds(&left))
                .unwrap_or_else(|| "an unrepresentable amount".to_string());
            return Err(EditError::BlendNoHandle {
                id: blend.id,
                detail: format!(
                    "{name} has only {after} of material after its out-point — the blend needs {span}"
                ),
            });
        }
    }
    Ok(())
}

/// A blend whose neighbouring clip's edge moved *outward* (a ripple extend):
/// the span is unchanged, so the side on that neighbour follows its new edge
/// and keeps its rate — otherwise the clip's material would play twice.
pub(super) fn shift_blend_side(
    tr: &Transition,
    a_side: bool,
    edge_source: Seconds,
) -> Result<Transition, EditError> {
    let mut out = tr.clone();
    if a_side {
        if let (
            TransitionSource::Clip {
                asset,
                effects,
                owner,
                ..
            },
            Some(rate),
        ) = (&tr.a, clip_side_rate(&tr.a, tr.dur)?)
        {
            let span = checked_timeline_span(tr.dur, rate)
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            out.a = TransitionSource::Clip {
                asset: *asset,
                src_in: edge_source,
                src_out: checked_add(&edge_source, &span)
                    .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?,
                effects: effects.clone(),
                owner: *owner,
            };
        }
    } else if let (
        TransitionSource::Clip {
            asset,
            effects,
            owner,
            ..
        },
        Some(rate),
    ) = (&tr.b, clip_side_rate(&tr.b, tr.dur)?)
    {
        let span =
            checked_timeline_span(tr.dur, rate).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
        out.b = TransitionSource::Clip {
            asset: *asset,
            src_in: checked_sub(&edge_source, &span)
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?,
            src_out: edge_source,
            effects: effects.clone(),
            owner: *owner,
        };
    }
    Ok(out)
}
