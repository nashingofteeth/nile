//! Playhead-based delete: dd leaves a gap and removes adjacent blends; a gap
//! under the playhead shrinks the timeline.

use crate::project::Project;
use crate::timeline::Segment;

use super::super::util::{merge_note, merge_pair, raw_index_at, track_at, video_track_index};
use super::super::{Batch, EditError, EditOp, planned_removal};
use super::delete::{
    delete_clip_by_id_on, delete_clip_ripple_by_id_on, delete_ripple_on,
    delete_segment_leaving_gap, delete_segment_on, delete_segment_ripple, near_transition,
};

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
        Segment::Clip(_) | Segment::Text(_) | Segment::Adjustment(_) | Segment::Sequence(_) => {
            let kind = match &seg {
                Segment::Clip(_) => "clip",
                Segment::Text(_) => "text",
                Segment::Adjustment(_) => "adjustment",
                Segment::Sequence(_) => "nested sequence",
                _ => unreachable!(),
            };
            delete_segment_leaving_gap(
                project,
                ti,
                si,
                seg,
                format!("delete {kind} (gap left behind)"),
            )
        }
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
