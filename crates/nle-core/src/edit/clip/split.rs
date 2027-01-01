//! Splitting one clip at the playhead into two clips.

use crate::project::Project;
use crate::time::{Seconds, checked_sub};
use crate::timeline::{MAX_TIMELINE_SECONDS, Segment};

use super::super::util::{
    IdCursor, at_least_a_frame, replace_with_many, snap, stamp, track_at, video_track_index,
};
use super::super::{Batch, EditError};

/// `c` — split the clip under the playhead on the first video track.
pub fn split(project: &Project, playhead: f64) -> Result<Batch, EditError> {
    split_on(project, video_track_index(project)?, playhead)
}

/// `c` — split the clip under the playhead into two clips.
pub fn split_on(project: &Project, track: usize, playhead: f64) -> Result<Batch, EditError> {
    let t = snap(project, playhead)?;
    let ti = track;
    let tr = track_at(project, ti)?;
    let si = tr.index_at(t).ok_or(EditError::NoSegment)?;
    let seg_start = tr.start_of(si);
    let left_len = checked_sub(&t, &seg_start).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    match &tr.segments[si] {
        Segment::Clip(c) => {
            let clip_dur = c
                .checked_duration()
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            if left_len <= Seconds::from_integer(0) || left_len >= clip_dur {
                return Err(EditError::NothingToTrim(stamp(project, &t)));
            }
            at_least_a_frame(project, &left_len)?;
            let right_len = checked_sub(&clip_dur, &left_len)
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            at_least_a_frame(project, &right_len)?;
            let left = c.split_left_at(left_len)?;
            let mut right = c.split_right_at(left_len)?;
            right.id = project.next_clip_id()?;
            right.link = None;
            let before = Segment::Clip(c.clone());
            Ok(Batch {
                ops: replace_with_many(
                    ti,
                    si,
                    &before,
                    vec![Segment::Clip(left), Segment::Clip(right)],
                ),
                desc: format!("split clip #{} at {}", c.id, stamp(project, &t)),
                ..Batch::default()
            })
        }
        Segment::Adjustment(a) => {
            if left_len <= Seconds::from_integer(0) || left_len >= a.duration {
                return Err(EditError::NothingToTrim(stamp(project, &t)));
            }
            at_least_a_frame(project, &left_len)?;
            let right_len = checked_sub(&a.duration, &left_len)
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            at_least_a_frame(project, &right_len)?;
            let left = a.split_left_at(left_len);
            let mut right = a.split_right_at(left_len)?;
            right.id = project.next_clip_id()?;
            let before = Segment::Adjustment(a.clone());
            Ok(Batch {
                ops: replace_with_many(
                    ti,
                    si,
                    &before,
                    vec![Segment::Adjustment(left), Segment::Adjustment(right)],
                ),
                desc: format!("split adjustment #{} at {}", a.id, stamp(project, &t)),
                ..Batch::default()
            })
        }
        Segment::Sequence(n) => {
            let dur = n
                .checked_duration()
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            if left_len <= Seconds::from_integer(0) || left_len >= dur {
                return Err(EditError::NothingToTrim(stamp(project, &t)));
            }
            at_least_a_frame(project, &left_len)?;
            let right_len =
                checked_sub(&dur, &left_len).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            at_least_a_frame(project, &right_len)?;
            let left = n.split_left_at(left_len)?;
            let mut right = n.split_right_at(left_len)?;
            right.id = project.next_clip_id()?;
            let before = Segment::Sequence(n.clone());
            Ok(Batch {
                ops: replace_with_many(
                    ti,
                    si,
                    &before,
                    vec![Segment::Sequence(left), Segment::Sequence(right)],
                ),
                desc: format!("split nested sequence #{} at {}", n.id, stamp(project, &t)),
                ..Batch::default()
            })
        }
        // A blend is not a gap: say what actually blocks the split.
        Segment::Transition(_) => Err(EditError::SplitTransition),
        Segment::Text(_) => Err(EditError::TextSplit),
        Segment::Gap(_) => Err(EditError::NoClip),
    }
}

fn split_nested_all(
    project: &Project,
    n: &crate::timeline::NestedSequence,
    left_len: Seconds,
    ids: &mut IdCursor<'_>,
) -> Result<
    Option<(
        crate::timeline::NestedSequence,
        crate::timeline::NestedSequence,
    )>,
    EditError,
> {
    let Some(dur) = n.checked_duration() else {
        return Ok(None);
    };
    if left_len <= Seconds::from_integer(0) || left_len >= dur {
        return Ok(None);
    }
    let Some(right_len) = checked_sub(&dur, &left_len) else {
        return Ok(None);
    };
    match (
        at_least_a_frame(project, &left_len),
        at_least_a_frame(project, &right_len),
    ) {
        (Err(EditError::NoFps), _) | (_, Err(EditError::NoFps)) => return Err(EditError::NoFps),
        (Ok(()), Ok(())) => {}
        _ => return Ok(None),
    }
    let left = n.split_left_at(left_len)?;
    let mut right = n.split_right_at(left_len)?;
    right.id = ids.take()?;
    Ok(Some((left, right)))
}

/// `C` — cut every clip strictly under the playhead on every track in one
/// batch. Tracks with a gap, transition, text, no segment, a clip edge, or a
/// sub-frame side are left untouched; if none can split, report `NoClip`.
pub fn split_all(project: &Project, playhead: f64) -> Result<Batch, EditError> {
    let t = snap(project, playhead)?;
    let mut ids = IdCursor::new(project);
    let mut ops = Vec::new();
    let mut cuts = 0usize;
    let mut adjustments = 0usize;
    for (ti, tr) in project.timeline.tracks.iter().enumerate() {
        let Some(si) = tr.index_at(t) else {
            continue;
        };
        let seg_start = tr.start_of(si);
        let left_len =
            checked_sub(&t, &seg_start).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
        match &tr.segments[si] {
            Segment::Clip(c) => {
                let clip_dur = c
                    .checked_duration()
                    .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
                if left_len <= Seconds::from_integer(0) || left_len >= clip_dur {
                    continue;
                }
                let right_len = checked_sub(&clip_dur, &left_len)
                    .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
                match (
                    at_least_a_frame(project, &left_len),
                    at_least_a_frame(project, &right_len),
                ) {
                    (Err(EditError::NoFps), _) | (_, Err(EditError::NoFps)) => {
                        return Err(EditError::NoFps);
                    }
                    (Ok(()), Ok(())) => {}
                    _ => continue,
                }
                let left = c.split_left_at(left_len)?;
                let mut right = c.split_right_at(left_len)?;
                right.id = ids.take()?;
                ops.extend(replace_with_many(
                    ti,
                    si,
                    &Segment::Clip(c.clone()),
                    vec![Segment::Clip(left), Segment::Clip(right)],
                ));
                cuts += 1;
            }
            Segment::Adjustment(a) => {
                if left_len <= Seconds::from_integer(0) || left_len >= a.duration {
                    continue;
                }
                let right_len = checked_sub(&a.duration, &left_len)
                    .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
                match (
                    at_least_a_frame(project, &left_len),
                    at_least_a_frame(project, &right_len),
                ) {
                    (Err(EditError::NoFps), _) | (_, Err(EditError::NoFps)) => {
                        return Err(EditError::NoFps);
                    }
                    (Ok(()), Ok(())) => {}
                    _ => continue,
                }
                let left = a.split_left_at(left_len);
                let mut right = a.split_right_at(left_len)?;
                right.id = ids.take()?;
                ops.extend(replace_with_many(
                    ti,
                    si,
                    &Segment::Adjustment(a.clone()),
                    vec![Segment::Adjustment(left), Segment::Adjustment(right)],
                ));
                cuts += 1;
                adjustments += 1;
            }
            Segment::Sequence(n) => {
                if let Some((left, right)) = split_nested_all(project, n, left_len, &mut ids)? {
                    ops.extend(replace_with_many(
                        ti,
                        si,
                        &Segment::Sequence(n.clone()),
                        vec![Segment::Sequence(left), Segment::Sequence(right)],
                    ));
                    cuts += 1;
                    adjustments += 1;
                }
            }
            _ => continue,
        }
    }
    if cuts == 0 {
        return Err(EditError::NoClip);
    }
    let desc = if adjustments == 0 {
        format!(
            "split {cuts} clip{} at {}",
            if cuts == 1 { "" } else { "s" },
            stamp(project, &t)
        )
    } else {
        format!(
            "split {cuts} segment{} at {}",
            if cuts == 1 { "" } else { "s" },
            stamp(project, &t)
        )
    };
    Ok(Batch {
        ops,
        desc,
        ..Batch::default()
    })
}
