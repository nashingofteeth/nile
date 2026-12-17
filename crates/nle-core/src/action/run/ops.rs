//! Target resolution: turn an action's [`Target`] into a track, a segment
//! index, or an extend [`Armed`] edge.
//!
//! These helpers are pure lookups. Keeping them apart from the executor
//! makes the id-vs-index distinction local: `Target::Clip` searches every
//! track because clip ids are unique across tracks, while position and
//! segment targets use the action's own track.

use crate::edit::{self, EditError, RemovedSpan};
use crate::extend::Armed;
use crate::project::Project;
use crate::time::secs_f64;
use crate::timeline::{Segment, Transition, TransitionSource};

use super::super::{Edge, Target};

/// The track an action's target lives on. Position and segment-index
/// targets use the action's own track; a clip id resolves wherever the
/// clip is (ids are unique across tracks), so `--clip N` needs no
/// `--track`.
pub(super) fn resolve_track(
    project: &Project,
    track: usize,
    target: Target,
) -> Result<usize, EditError> {
    match target {
        Target::Clip(id) => project
            .timeline
            .tracks
            .iter()
            .position(|t| t.clip_or_text_index(id).is_some())
            .ok_or(EditError::ClipNotFound(id)),
        _ => {
            if project.timeline.track(track).is_none() {
                return Err(EditError::TrackNotFound(track));
            }
            Ok(track)
        }
    }
}

/// The delete op for a target: under a position, a clip by id, or a
/// segment by index.
pub(super) fn delete_batch(
    project: &Project,
    track: usize,
    target: Target,
    ripple: bool,
) -> Result<edit::Batch, EditError> {
    match target {
        Target::At(t) => {
            if ripple {
                edit::delete_ripple_on(project, track, t)
            } else {
                edit::delete_under_on(project, track, t)
            }
        }
        Target::Clip(id) => {
            if ripple {
                edit::delete_clip_ripple_by_id_on(project, track, id)
            } else {
                edit::delete_clip_by_id_on(project, track, id)
            }
        }
        Target::Segment(index) => edit::delete_segment_on(project, track, index, ripple),
    }
}

/// The timeline span a ripple delete actually removes from the base track:
/// the addressed clip/gap plus any adjacent blend that disappears with it. A
/// transition is not a span (its removal restores the neighbours' handles), so
/// it returns `None`.
///
/// The sync planner needs this explicit span: a blend on the deleted boundary
/// restores the follower's borrowed handle, so the exact suffix match in
/// `track_shift` no longer sees where the removed span began. An edge blend
/// with no surviving clip on its far side is removed *with* its span, so it
/// extends the span even though the addressed clip starts after it
/// (`docs/pitfalls/transitions.md`).
pub(super) fn delete_span(
    project: &Project,
    track: usize,
    target: Target,
) -> Result<Option<RemovedSpan>, EditError> {
    let (index, segment) = segment_index_at(project, track, target)?;
    if matches!(segment, Segment::Transition(_)) {
        return Ok(None);
    }
    let tr = &project.timeline.tracks[track];
    let mut start = tr.start_of(index);
    let mut end = start + segment.duration();

    if index > 0
        && let Segment::Transition(blend) = &tr.segments[index - 1]
    {
        let far = index.checked_sub(2).and_then(|i| tr.segments.get(i));
        // A surviving Gap absorbs the blend span (the delete folds `dur` into
        // it), so that span did not disappear from this track.
        if !restores_left(far, blend) && !matches!(far, Some(Segment::Gap(_))) {
            start = tr.start_of(index - 1);
        }
    }
    if index + 1 < tr.segments.len()
        && let Segment::Transition(blend) = &tr.segments[index + 1]
    {
        let far = tr.segments.get(index + 2);
        if !restores_right(far, blend) && !matches!(far, Some(Segment::Gap(_))) {
            end = tr.start_of(index + 1) + blend.dur;
        }
    }
    Ok(Some(RemovedSpan::new(start, end)))
}

/// The timeline span a whole-segment Extract removes from the base track,
/// including boundary blends that disappear with the range. Unlike a single
/// delete, a range can swallow a boundary transition without restoring a
/// handle (stale neighbour or no left neighbour), so that blend's span is
/// part of the removed interval. A lone transition keeps the `dd` shape and
/// returns `None`, letting the structural diff plan the sync.
pub(super) fn delete_range_span(
    project: &Project,
    track: usize,
    start: usize,
    end: usize,
) -> Result<Option<RemovedSpan>, EditError> {
    let tr = project
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?;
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

/// The segment a target addresses, for yank/extend resolution.
pub(super) fn segment_at(
    project: &Project,
    track: usize,
    target: Target,
) -> Result<Segment, EditError> {
    let (index, _) = segment_index_at(project, track, target)?;
    Ok(project.timeline.tracks[track].segments[index].clone())
}

/// The segment index a target addresses. `Target::At` resolves from the
/// *unsnapped* position: rounding `--at` first can move it across a cut
/// (`1.99` snaps to the next clip at 30 fps), which addressed the wrong
/// neighbour near a cut.
pub(super) fn segment_index_at(
    project: &Project,
    track: usize,
    target: Target,
) -> Result<(usize, &Segment), EditError> {
    let t = project
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?;
    let index = match target {
        Target::At(at) => edit::raw_index_at(t, at, true)?.ok_or(EditError::NoSegment)?,
        Target::Clip(id) => t
            .clip_or_text_index(id)
            .ok_or(EditError::ClipNotFound(id))?,
        Target::Segment(index) => {
            if index >= t.segments.len() {
                return Err(EditError::SegmentNotFound(index));
            }
            index
        }
    };
    Ok((index, &t.segments[index]))
}

/// Resolve a target + edge to the boundary an extend commits on. A gap
/// has no clip id: its head/tail are the two `Armed` gap forms.
pub(super) fn arm(
    project: &Project,
    track: usize,
    target: Target,
    edge: Edge,
) -> Result<Armed, EditError> {
    let head = edge == Edge::In;
    if let Target::Clip(id) = target {
        if let Some(t) = project.timeline.track(track)
            && let Some(i) = t.clip_or_text_index(id)
            && matches!(t.segments[i], Segment::Text(_))
        {
            return Err(EditError::TextExtend);
        }
        return Ok(Armed::Clip { id, head });
    }
    let (index, seg) = segment_index_at(project, track, target)?;
    match seg {
        Segment::Clip(c) => Ok(Armed::Clip { id: c.id, head }),
        Segment::Gap(_) => Ok(if head {
            Armed::GapHead { index }
        } else {
            Armed::GapTail { index }
        }),
        // A transition isn't material to extend; phase 1 refuses it.
        Segment::Transition(_) => Err(EditError::Transition),
        // Text has no source material to pull from (v1).
        Segment::Text(_) => Err(EditError::TextExtend),
    }
}

/// The register description shown on a yank.
pub(super) fn yank_desc(project: &Project, seg: &Segment) -> String {
    match seg {
        Segment::Clip(c) => format!("yanked clip #{}", c.id),
        Segment::Gap(g) => match project.fps {
            Some(f) => format!(
                "yanked gap (f{})",
                (secs_f64(&g.duration) * secs_f64(&f)).round() as i64
            ),
            None => "yanked gap".to_string(),
        },
        Segment::Transition(t) => format!("yanked transition #{}", t.id),
        Segment::Text(t) => format!("yanked text #{}", t.id),
    }
}
