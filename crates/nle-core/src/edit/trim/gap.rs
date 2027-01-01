//! Gap trims: `i`/`o` on a gap region and the ripple-only variants.

use crate::project::Project;
use crate::time::{Seconds, checked_add, checked_sub};
use crate::timeline::{Gap, MAX_TIMELINE_SECONDS, Segment};

use super::super::util::{gap_region_at, snap, stamp, track_at, video_track_index};
use super::super::{Batch, EditError, EditOp, planned_removal};

/// Whether the playhead sits in a gap on the first video track (false when
/// there is no video track).
pub fn is_gap_at(project: &Project, playhead: f64) -> bool {
    video_track_index(project)
        .map(|ti| is_gap_at_on(project, ti, playhead))
        .unwrap_or(false)
}

/// Move the in-edge of the gap at the playhead left, rippling followers.
pub fn ripple_gap_in(project: &Project, playhead: f64) -> Result<Batch, EditError> {
    ripple_gap_in_on(project, video_track_index(project)?, playhead)
}

/// Move the out-edge of the gap at the playhead left, rippling followers.
pub fn ripple_gap_out(project: &Project, playhead: f64) -> Result<Batch, EditError> {
    ripple_gap_out_on(project, video_track_index(project)?, playhead)
}

/// Shrink a gap region `[first..=last]` by `delta`. The region has no internal
/// identity, so it always collapses to one surviving gap (or none), never two
/// adjacent `Gap` segments; the followers slide left by `delta`.
pub(super) fn shrink_gap_region(
    ti: usize,
    segs: &[Segment],
    first: usize,
    last: usize,
    delta: Seconds,
) -> Result<Vec<EditOp>, EditError> {
    let mut total = Seconds::from_integer(0);
    for seg in &segs[first..=last] {
        let dur = match seg {
            Segment::Gap(g) => g.duration,
            Segment::Clip(_)
            | Segment::Transition(_)
            | Segment::Text(_)
            | Segment::Adjustment(_)
            | Segment::Sequence(_) => {
                unreachable!("region is gaps")
            }
        };
        total = checked_add(&total, &dur).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    }
    let remaining = checked_sub(&total, &delta).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    if remaining <= Seconds::from_integer(0) {
        return Ok((first..=last)
            .rev()
            .map(|index| EditOp::Remove {
                track: ti,
                index,
                segment: segs[index].clone(),
            })
            .collect());
    }
    let mut ops = vec![EditOp::Replace {
        track: ti,
        index: first,
        before: segs[first].clone(),
        after: Segment::Gap(Gap {
            duration: remaining,
        }),
    }];
    for index in ((first + 1)..=last).rev() {
        ops.push(EditOp::Remove {
            track: ti,
            index,
            segment: segs[index].clone(),
        });
    }
    Ok(ops)
}

/// Is the (snapped) playhead inside a gap?
pub fn is_gap_at_on(project: &Project, track: usize, playhead: f64) -> bool {
    match snap(project, playhead) {
        Ok(t) => gap_region_at(project, track, &t).is_ok(),
        Err(_) => false,
    }
}

/// `i`/`I` on a gap: ripple-trim the region's in-edge. Unlike `trim_in`,
/// no neighbouring clip grows into the gap — it simply loses `delta` and
/// the followers slide left. `t` is the resolved edge for this trim (from
/// `dispatch_edge` it is the exact clamped route edge, possibly off the
/// frame grid), not a re-snapped playhead.
pub(super) fn ripple_gap_in_at(
    project: &Project,
    track: usize,
    t: &Seconds,
) -> Result<Batch, EditError> {
    let (ti, first, last, rs, _re) = gap_region_at(project, track, t)?;
    let delta = t - rs;
    if delta <= Seconds::from_integer(0) {
        return Err(EditError::NothingToTrim(stamp(project, t)));
    }
    let ops = shrink_gap_region(ti, &track_at(project, ti)?.segments, first, last, delta)?;
    let batch = Batch {
        ops,
        desc: format!("ripple trim gap in to {}", stamp(project, t)),
        ..Batch::default()
    };
    planned_removal(project, ti, batch, Some(rs))
}

/// `o`/`O` on a gap: ripple-trim the region's out-edge, the mirror of
/// `ripple_gap_in`. `t` is the resolved edge for this trim (from
/// `dispatch_edge` it is the exact clamped route edge, possibly off the
/// frame grid), not a re-snapped playhead.
pub(super) fn ripple_gap_out_at(
    project: &Project,
    track: usize,
    t: &Seconds,
) -> Result<Batch, EditError> {
    let (ti, first, last, _rs, re) = gap_region_at(project, track, t)?;
    let delta = re - t;
    if delta <= Seconds::from_integer(0) {
        return Err(EditError::NothingToTrim(stamp(project, t)));
    }
    let ops = shrink_gap_region(ti, &track_at(project, ti)?.segments, first, last, delta)?;
    let batch = Batch {
        ops,
        desc: format!("ripple trim gap out to {}", stamp(project, t)),
        ..Batch::default()
    };
    planned_removal(project, ti, batch, Some(*t))
}

/// `i`/`I` on a gap at a playhead position.
pub fn ripple_gap_in_on(
    project: &Project,
    track: usize,
    playhead: f64,
) -> Result<Batch, EditError> {
    let t = snap(project, playhead)?;
    ripple_gap_in_at(project, track, &t)
}

/// `o`/`O` on a gap at a playhead position.
pub fn ripple_gap_out_on(
    project: &Project,
    track: usize,
    playhead: f64,
) -> Result<Batch, EditError> {
    let t = snap(project, playhead)?;
    ripple_gap_out_at(project, track, &t)
}
