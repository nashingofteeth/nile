//! Splitting one clip at the playhead into two clips.

use crate::project::Project;
use crate::time::{Seconds, checked_sub};
use crate::timeline::{MAX_TIMELINE_SECONDS, Segment};

use super::super::util::{
    at_least_a_frame, replace_with_many, snap, stamp, track_at, video_track_index,
};
use super::super::{Batch, EditError};

/// `s` — split the clip under the playhead on the first video track.
pub fn split(project: &Project, playhead: f64) -> Result<Batch, EditError> {
    split_on(project, video_track_index(project)?, playhead)
}

/// `s` — split the clip under the playhead into two clips.
pub fn split_on(project: &Project, track: usize, playhead: f64) -> Result<Batch, EditError> {
    let t = snap(project, playhead)?;
    let ti = track;
    let tr = track_at(project, ti)?;
    let si = tr.index_at(t).ok_or(EditError::NoSegment)?;
    let c = match &tr.segments[si] {
        Segment::Clip(c) => c.clone(),
        // A blend is not a gap: say what actually blocks the split.
        Segment::Transition(_) => return Err(EditError::SplitTransition),
        Segment::Text(_) => return Err(EditError::TextSplit),
        Segment::Gap(_) => return Err(EditError::NoClip),
    };
    let seg_start = tr.start_of(si);
    let left_len = checked_sub(&t, &seg_start).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let clip_dur = c
        .checked_duration()
        .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    if left_len <= Seconds::from_integer(0) || left_len >= clip_dur {
        return Err(EditError::NothingToTrim(stamp(project, &t)));
    }
    at_least_a_frame(project, &left_len)?;
    let right_len =
        checked_sub(&clip_dur, &left_len).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    at_least_a_frame(project, &right_len)?;

    let left = c.split_left_at(left_len);
    let mut right = c.split_right_at(left_len);
    right.id = project.next_clip_id()?;
    let left = Segment::Clip(left);
    let right = Segment::Clip(right);
    Ok(Batch {
        ops: replace_with_many(ti, si, &Segment::Clip(c.clone()), vec![left, right]),
        desc: format!("split clip #{} at {}", c.id, stamp(project, &t)),
    })
}
