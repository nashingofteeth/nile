//! Inserting gap material: `_` at the playhead and the append-at-end path.

use crate::project::Project;
use crate::time::{Seconds, checked_add, checked_frames_to_seconds, checked_mul, checked_sub};
use crate::timeline::{Gap, MAX_TIMELINE_SECONDS, Segment, Track};

use super::super::extend::extend_gap_ending_at;
use super::super::util::{
    coalesce_gaps_in_batch, replace_with_many, secs_f64, snap, split_sides, stamp, track_at,
    video_track_index,
};
use super::super::{Batch, EditError, EditOp, planned};
use super::insert::plain_insert;

/// `_` — insert `frames` of gap at the playhead on the first video track.
pub fn insert_gap(project: &Project, playhead: f64, frames: i64) -> Result<Batch, EditError> {
    insert_gap_on(project, video_track_index(project)?, playhead, frames)
}

/// The ops appending `payload` at/past the track end: the void between the
/// track's end and the playhead becomes a gap — coalesced with the payload when
/// it is itself a gap, and absorbed by the trailing gap when the track already
/// ends in one, so the track never holds two adjacent gap segments.
///
/// Takes the track rather than its length: the caller cannot pass a length that
/// disagrees with the segments the void is merged into.
pub(super) fn append_at_end(
    ti: usize,
    track: &Track,
    void: Seconds,
    payload: Segment,
) -> Result<Vec<EditOp>, EditError> {
    let len = track.segments.len();
    if let (Some(have), Some(last)) = (
        match track.segments.last() {
            Some(Segment::Gap(g)) => Some(g.duration),
            _ => None,
        },
        track.segments.last(),
    ) {
        // A trailing gap already covers the track's end: grow it by the void
        // and let a gap payload merge into it, instead of inserting a second
        // gap beside it.
        let zero = Seconds::from_integer(0);
        let span = if void > zero { void } else { zero };
        let grown = checked_add(&have, &span).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
        return Ok(match payload {
            Segment::Gap(pg) => {
                let total = checked_add(&grown, &pg.duration)
                    .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
                vec![EditOp::Replace {
                    track: ti,
                    index: len - 1,
                    before: last.clone(),
                    after: Segment::Gap(Gap { duration: total }),
                }]
            }
            payload if span > zero => vec![
                EditOp::Replace {
                    track: ti,
                    index: len - 1,
                    before: last.clone(),
                    after: Segment::Gap(Gap { duration: grown }),
                },
                EditOp::Insert {
                    track: ti,
                    index: len,
                    segment: payload,
                },
            ],
            payload => vec![EditOp::Insert {
                track: ti,
                index: len,
                segment: payload,
            }],
        });
    }
    if void <= Seconds::from_integer(0) {
        return Ok(vec![EditOp::Insert {
            track: ti,
            index: len,
            segment: payload,
        }]);
    }
    Ok(match payload {
        Segment::Gap(pg) => {
            let total =
                checked_add(&void, &pg.duration).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            vec![EditOp::Insert {
                track: ti,
                index: len,
                segment: Segment::Gap(Gap { duration: total }),
            }]
        }
        payload => vec![
            EditOp::Insert {
                track: ti,
                index: len,
                segment: Segment::Gap(Gap { duration: void }),
            },
            EditOp::Insert {
                track: ti,
                index: len + 1,
                segment: payload,
            },
        ],
    })
}

/// Append a gap payload at/past the track end, coalescing any trailing
/// adjacent-gap region with the void and payload.
fn insert_gap_at_end(
    project: &Project,
    ti: usize,
    track: &Track,
    t: Seconds,
    gap: Segment,
) -> Result<Batch, EditError> {
    let end = track.end();
    let void = checked_sub(&t, &end).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let batch = coalesce_gaps_in_batch(
        project,
        ti,
        Batch {
            ops: append_at_end(ti, track, void, gap)?,
            desc: format!("insert gap at {}", stamp(project, &t)),
            ..Batch::default()
        },
    )?;
    planned(project, ti, batch)
}

/// Resolve a frame-count gap insertion into the snapped playhead and gap
/// segment, bounded before conversion so hostile frame counts refuse cleanly.
fn gap_at(project: &Project, playhead: f64, frames: i64) -> Result<(Seconds, Segment), EditError> {
    if frames < 1 {
        return Err(EditError::TooShort);
    }
    let t = snap(project, playhead)?;
    let fps = project.fps.ok_or(EditError::NoFps)?;
    let limit = Seconds::from_integer(MAX_TIMELINE_SECONDS);
    let max_frames = checked_mul(&limit, &fps)
        .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?
        .to_integer();
    if frames > max_frames {
        return Err(EditError::TooLong(MAX_TIMELINE_SECONDS));
    }
    let gap = Segment::Gap(Gap {
        duration: checked_frames_to_seconds(frames, fps)
            .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?,
    });
    let gap_end =
        checked_add(&t, &gap.duration()).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    if gap_end > limit {
        return Err(EditError::TooLong(MAX_TIMELINE_SECONDS));
    }
    Ok((t, gap))
}

/// `_` — insert `frames` of gap at the playhead. Over a clip it splits
/// the clip and inserts the gap between the halves (the tail slides
/// right); over a gap it lengthens that gap; past the end the void plus
/// the new gap. Everything grows by `frames`.
pub fn insert_gap_on(
    project: &Project,
    ti: usize,
    playhead: f64,
    frames: i64,
) -> Result<Batch, EditError> {
    let (t, gap) = gap_at(project, playhead, frames)?;
    let track = track_at(project, ti)?;
    if track.segments.is_empty() && t < Seconds::from_integer(0) {
        return Err(EditError::NoSegment);
    }
    let desc = format!("insert gap at {}", stamp(project, &t));

    // At a blend's far edge the gap belongs before the blend: it must move
    // with the incoming clip, never separate the blend from the picture it
    // blends into (a visible black frame). A gap already ending there just
    // grows, which moves the blend the same way.
    if let Some(si) = track.index_at(t)
        && track.start_of(si) == t
        && si > 0
        && matches!(track.segments[si], Segment::Clip(_))
        && matches!(
            &track.segments[si - 1],
            Segment::Transition(tr)
                if matches!(tr.b, crate::timeline::TransitionSource::Clip { .. })
        )
    {
        let start = track.start_of(si - 1);
        if let Some(mut batch) =
            extend_gap_ending_at(project, ti, secs_f64(&start), gap.duration(), true)?
        {
            batch.desc = desc;
            return planned(project, ti, batch);
        }
        let mut batch = plain_insert(ti, track, si - 1, vec![gap], &desc);
        batch.desc = desc;
        return planned(project, ti, batch);
    }

    // A gap ending exactly at the playhead absorbs the insert rather than
    // spawning a second, adjacent gap (the rule `paste` already uses). This
    // also covers a trailing gap at the track end. Ripple growth = followers
    // shift right, which is what inserting frames means.
    if let Some(mut batch) = extend_gap_ending_at(project, ti, playhead, gap.duration(), true)? {
        batch.desc = desc;
        return planned(project, ti, batch);
    }

    // At/past the end: bridge the void (if any), coalesced with the new gap.
    if track.segments.is_empty() || t >= track.end() {
        return insert_gap_at_end(project, ti, track, t, gap);
    }

    let si = track.index_at(t).ok_or(EditError::NoSegment)?;
    let seg = track.segments[si].clone();
    let seg_start = track.start_of(si);
    let off = checked_sub(&t, &seg_start).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;

    match &seg {
        // `_` on a transition would split it; refuse (phase 1).
        Segment::Transition(_) => Err(EditError::Transition),
        // At the exact text/nested start nothing splits: insert before it.
        Segment::Text(_) | Segment::Sequence(_) if off == Seconds::from_integer(0) => {
            insert_gap_before_text(project, ti, si, &seg, gap, &t)
        }
        // A gap inside a text would need to split the text (v1 refuses).
        Segment::Text(_) => Err(EditError::TextSplit),
        Segment::Adjustment(a) => split_adjustment_for_gap(project, ti, si, &seg, gap, a, off, t),
        Segment::Sequence(n) => split_nested_for_gap(project, ti, si, &seg, gap, n, off, t),
        // Over a gap: add to it.
        Segment::Gap(g) => {
            let grown = checked_add(&g.duration, &gap.duration())
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            let batch = coalesce_gaps_in_batch(
                project,
                ti,
                Batch {
                    ops: replace_with_many(
                        ti,
                        si,
                        &seg,
                        vec![Segment::Gap(Gap { duration: grown })],
                    ),
                    desc: format!("insert gap at {}", stamp(project, &t)),
                    ..Batch::default()
                },
            )?;
            planned(project, ti, batch)
        }
        // Over a clip: split it at the playhead, gap between the halves.
        Segment::Clip(c) => {
            // A split within a frame of either edge is that edge: no slivers.
            let (head_ok, tail_ok) = split_sides(project, c.duration(), off);
            // Only a split (head present) gives the tail a fresh id; an
            // insert-before keeps the original id. Keep the cursor lazy so a
            // full id space does not refuse a legal no-id edit.
            let mut next = project.next_clip_id().ok();
            let mut pieces: Vec<Segment> = Vec::new();
            if head_ok {
                pieces.push(Segment::Clip(c.split_left_at(off)?));
            }
            pieces.push(gap);
            if tail_ok {
                // The tail keeps the id when the head is absent (insert-before),
                // else gets a fresh one (a split).
                let id = if head_ok {
                    Project::take_clip_id(&mut next)?
                } else {
                    c.id
                };
                let mut tail = c.split_right_at(off)?;
                tail.id = id;
                if head_ok {
                    tail.link = None;
                }
                pieces.push(Segment::Clip(tail));
            }
            let batch = Batch {
                ops: replace_with_many(ti, si, &seg, pieces),
                desc: format!("insert gap at {}", stamp(project, &t)),
                ..Batch::default()
            };
            planned(project, ti, batch)
        }
    }
}

fn insert_gap_before_text(
    project: &Project,
    ti: usize,
    si: usize,
    seg: &Segment,
    gap: Segment,
    t: &Seconds,
) -> Result<Batch, EditError> {
    planned(
        project,
        ti,
        Batch {
            ops: replace_with_many(ti, si, seg, vec![gap, seg.clone()]),
            desc: format!("insert gap at {}", stamp(project, t)),
            ..Batch::default()
        },
    )
}

/// Insert `gap` inside a nested-sequence segment: split its window around the
/// cut, giving the right half a fresh id unless the insert lands at the head.
#[allow(clippy::too_many_arguments)]
fn split_nested_for_gap(
    project: &Project,
    ti: usize,
    si: usize,
    seg: &Segment,
    gap: Segment,
    n: &crate::timeline::NestedSequence,
    off: Seconds,
    t: Seconds,
) -> Result<Batch, EditError> {
    let dur = n
        .checked_duration()
        .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let (head_ok, tail_ok) = split_sides(project, dur, off);
    let mut next = project.next_clip_id().ok();
    let mut pieces: Vec<Segment> = Vec::new();
    if head_ok {
        pieces.push(Segment::Sequence(n.split_left_at(off)?));
    }
    pieces.push(gap);
    if tail_ok {
        let id = if head_ok {
            Project::take_clip_id(&mut next)?
        } else {
            n.id
        };
        let mut tail = n.split_right_at(off)?;
        tail.id = id;
        pieces.push(Segment::Sequence(tail));
    }
    let batch = Batch {
        ops: replace_with_many(ti, si, seg, pieces),
        desc: format!("insert gap at {}", stamp(project, &t)),
        ..Batch::default()
    };
    planned(project, ti, batch)
}

/// Insert `gap` inside an adjustment layer: split around the cut, giving the
/// right half a fresh id unless the insert lands at the head.
#[allow(clippy::too_many_arguments)]
fn split_adjustment_for_gap(
    project: &Project,
    ti: usize,
    si: usize,
    seg: &Segment,
    gap: Segment,
    a: &crate::timeline::AdjustmentSegment,
    off: Seconds,
    t: Seconds,
) -> Result<Batch, EditError> {
    let (head_ok, tail_ok) = split_sides(project, a.duration, off);
    let mut next = project.next_clip_id().ok();
    let mut pieces: Vec<Segment> = Vec::new();
    if head_ok {
        pieces.push(Segment::Adjustment(a.split_left_at(off)));
    }
    pieces.push(gap);
    if tail_ok {
        let id = if head_ok {
            Project::take_clip_id(&mut next)?
        } else {
            a.id
        };
        let mut tail = a.split_right_at(off)?;
        tail.id = id;
        pieces.push(Segment::Adjustment(tail));
    }
    let batch = Batch {
        ops: replace_with_many(ti, si, seg, pieces),
        desc: format!("insert gap at {}", stamp(project, &t)),
        ..Batch::default()
    };
    planned(project, ti, batch)
}
