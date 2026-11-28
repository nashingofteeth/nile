//! `I`/`O`: ripple trims, which drop the leftover-gap ops on a clip.

use crate::project::Project;
use crate::timeline::Segment;

use super::super::util::{clip_at, snap, video_track_index};
use super::super::{Batch, EditError, EditOp};
use super::blend::trim_beside_blend_on;
use super::edge::{trim_in_on, trim_out_on};

/// `I` — ripple trim of the in-point: followers slide left by the amount
/// trimmed.
pub fn trim_in_ripple(project: &Project, playhead: f64) -> Result<Batch, EditError> {
    trim_in_ripple_on(project, video_track_index(project)?, playhead)
}

/// `O` — ripple trim of the out-point: followers slide left by the amount
/// trimmed.
pub fn trim_out_ripple(project: &Project, playhead: f64) -> Result<Batch, EditError> {
    trim_out_ripple_on(project, video_track_index(project)?, playhead)
}

/// `I` — ripple trim-in: the clip's head is cut at the playhead and the
/// followers slide left (no gap is left behind). On a gap, identical to
/// `i` (gap trims are inherently ripple).
pub fn trim_in_ripple_on(
    project: &Project,
    track: usize,
    playhead: f64,
) -> Result<Batch, EditError> {
    // Ripple strips the leftover-gap ops, but only when the playhead is
    // on a clip (gap-region trims are inherently ripple and keep theirs).
    let t = snap(project, playhead)?;
    if let Ok((_, si, _)) = clip_at(project, track, &t)
        && let Some(batch) = trim_beside_blend_on(project, track, si, t, false, true)?
    {
        return Ok(batch);
    }
    let on_clip = clip_at(project, track, &t).is_ok();
    match trim_in_on(project, track, playhead) {
        Ok(mut batch) => {
            if on_clip {
                batch.ops.retain(|op| {
                    !matches!(
                        op,
                        EditOp::Insert {
                            segment: Segment::Gap(_),
                            ..
                        } | EditOp::Replace {
                            before: Segment::Gap(_),
                            ..
                        }
                    )
                });
            }
            Ok(batch)
        }
        Err(e) => Err(e),
    }
}

/// `O` — ripple trim-out: the clip's tail is cut at the playhead and the
/// followers slide left (no gap left behind). On a gap, identical to `o`.
pub fn trim_out_ripple_on(
    project: &Project,
    track: usize,
    playhead: f64,
) -> Result<Batch, EditError> {
    let t = snap(project, playhead)?;
    if let Ok((_, si, _)) = clip_at(project, track, &t)
        && let Some(batch) = trim_beside_blend_on(project, track, si, t, true, true)?
    {
        return Ok(batch);
    }
    let on_clip = clip_at(project, track, &t).is_ok();
    match trim_out_on(project, track, playhead) {
        Ok(mut batch) => {
            if on_clip {
                batch.ops.retain(|op| {
                    !matches!(
                        op,
                        EditOp::Insert {
                            segment: Segment::Gap(_),
                            ..
                        } | EditOp::Replace {
                            before: Segment::Gap(_),
                            ..
                        }
                    )
                });
            }
            Ok(batch)
        }
        Err(e) => Err(e),
    }
}
