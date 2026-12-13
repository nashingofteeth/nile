//! Which segment a trim addresses, resolved before the frame snap.
//!
//! `--at 1.99` beside a cut at 2.0 snaps to 2.0 (30 fps) and used to address
//! the *next* clip; `trim-out` then deleted it. Targeting now reads the raw
//! position, and only the edge inside that segment is snapped/clamped, so
//! rounding can never cross a cut.
//!
//! A trim never deletes a clip: at the clip's opposite edge the edge clamps to
//! one visible frame (source span = one frame × speed), leaving a gap or
//! rippling as the caller asked. Gaps and transitions keep the consume rule —
//! they are not clips. A blend's outer edge is a no-op for the neighbour on
//! the far side (`blend_ends_at`/`blend_starts_at`).

use crate::project::Project;
use crate::time::{Seconds, checked_frames_to_seconds};
use crate::timeline::{Segment, Track};

use super::super::EditError;
use super::super::transitions::{blend_ends_at, blend_starts_at};
use super::super::util::{exact_time, raw_index_at, snap, track_at};

/// Where the trim edge lands once its segment is known.
pub(super) enum TrimRoute {
    /// Move `index`'s edge to `edge`: a frame boundary clamped to stay inside
    /// the segment (a clip keeps at least one visible frame).
    Edge { index: usize, edge: Seconds },
    /// The raw position is a gap's or transition's own edge, so it is
    /// consumed whole (a clip clamps to one frame instead).
    Consume(usize),
    /// A blend owns the neighbour's edge here: nothing to trim.
    Nothing,
}

/// Resolve a positional trim (`--at`, the keys' playhead).
pub(super) fn route_at(
    project: &Project,
    track: usize,
    at: f64,
    out: bool,
) -> Result<TrimRoute, EditError> {
    let tr = track_at(project, track)?;
    let Some(index) = raw_index_at(tr, at, out)? else {
        // An in edge at 0 has nothing on its side; a leading gap's head is
        // where an *out* edge begins.
        return Ok(TrimRoute::Nothing);
    };
    route_on(project, tr, index, at, out)
}

fn route_on(
    project: &Project,
    tr: &Track,
    index: usize,
    at: f64,
    out: bool,
) -> Result<TrimRoute, EditError> {
    let segment = &tr.segments[index];
    let start = tr.start_of(index);
    let end = start + segment.duration();
    let raw = exact_time(at)?;
    let far = if out { raw == start } else { raw == end };
    if far {
        return Ok(match segment {
            Segment::Clip(_) => {
                // A blend's outer edge is not the clip's edge: trimming there
                // is a no-op, not a one-frame clip.
                let blend = if out {
                    blend_ends_at(tr, raw)
                } else {
                    blend_starts_at(tr, raw)
                };
                if blend {
                    return Ok(TrimRoute::Nothing);
                }
                match one_frame_edge(project, start, end, out) {
                    Some(edge) => TrimRoute::Edge { index, edge },
                    // A one-frame clip is already as short as a trim allows.
                    None => TrimRoute::Nothing,
                }
            }
            // Gaps and transitions keep the consume rule: they are not clips.
            Segment::Gap(_) | Segment::Transition(_) => TrimRoute::Consume(index),
        });
    }
    match clamp_inside(project, start, end, at) {
        Some(edge) => Ok(TrimRoute::Edge { index, edge }),
        // Below two frames there is no interior frame to move the edge to.
        None => Ok(TrimRoute::Nothing),
    }
}

/// The nearest frame boundary to `at`, clamped to `[start + frame, end - frame]`
/// so the segment keeps at least one visible frame on both sides.
fn clamp_inside(project: &Project, start: Seconds, end: Seconds, at: f64) -> Option<Seconds> {
    let frame = frame(project)?;
    let lo = start + frame;
    let hi = end - frame;
    if lo > hi {
        return None;
    }
    let snapped = snap(project, at).ok()?;
    Some(snapped.max(lo).min(hi))
}

/// The edge one visible frame in from the addressed side: the shortest span a
/// trim may leave (source span = one frame × the clip's speed downstream).
fn one_frame_edge(project: &Project, start: Seconds, end: Seconds, out: bool) -> Option<Seconds> {
    let frame = frame(project)?;
    if start + frame >= end {
        return None;
    }
    Some(if out { start + frame } else { end - frame })
}

fn frame(project: &Project) -> Option<Seconds> {
    match project.fps {
        // Without a rate the model's grid is whole seconds (`snap`), so use
        // the same unit as its "one frame".
        None => Some(Seconds::from_integer(1)),
        Some(fps) => checked_frames_to_seconds(1, fps),
    }
}
