//! Target resolution: turn an action's [`Target`] into a track, a segment
//! index, or an extend [`Armed`] edge.
//!
//! These helpers are pure lookups. Keeping them apart from the executor
//! makes the id-vs-index distinction local: `Target::Clip` searches every
//! track because clip ids are unique across tracks, while position and
//! segment targets use the action's own track.

use crate::edit::{self, EditError};
use crate::extend::Armed;
use crate::project::Project;
use crate::time::secs_f64;
use crate::timeline::Segment;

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
            .position(|t| t.clip_addressed_index(id).is_some())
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
        {
            match t.segments[i] {
                Segment::Text(_) => return Err(EditError::TextExtend),
                Segment::Adjustment(_) => return Err(EditError::AdjustmentExtend),
                Segment::Sequence(_) => return Err(EditError::NestedExtend),
                _ => {}
            }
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
        Segment::Adjustment(_) => Err(EditError::AdjustmentExtend),
        Segment::Sequence(_) => Err(EditError::NestedExtend),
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
        Segment::Adjustment(a) => format!("yanked adjustment #{}", a.id),
        Segment::Sequence(n) => format!("yanked nested sequence #{}", n.id),
    }
}
