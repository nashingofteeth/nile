//! Gap trims: `i`/`o` on a gap region and the ripple-only variants.

use crate::project::Project;
use crate::time::Seconds;
use crate::timeline::{Gap, Segment};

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

/// Shrink a gap region `[first..=last]` by `delta`, eating from the front
/// (`front`) or the back. Fully-eaten gap segments are removed and a
/// survivor shortened; the net effect is the gap losing `delta` with the
/// followers sliding left.
pub(super) fn shrink_gap_region(
    ti: usize,
    segs: &[Segment],
    first: usize,
    last: usize,
    delta: Seconds,
    front: bool,
) -> Vec<EditOp> {
    let mut ops = Vec::new();
    if front {
        let mut remaining = delta;
        for seg in &segs[first..=last] {
            let g_dur = match seg {
                Segment::Gap(g) => g.duration,
                Segment::Clip(_)
                | Segment::Transition(_)
                | Segment::Text(_)
                | Segment::Adjustment(_) => {
                    unreachable!("region is gaps")
                }
            };
            if g_dur > remaining {
                ops.push(EditOp::Replace {
                    track: ti,
                    index: first,
                    before: Segment::Gap(Gap { duration: g_dur }),
                    after: Segment::Gap(Gap {
                        duration: g_dur - remaining,
                    }),
                });
                break;
            }
            ops.push(EditOp::Remove {
                track: ti,
                index: first,
                segment: Segment::Gap(Gap { duration: g_dur }),
            });
            remaining -= g_dur;
        }
    } else {
        let mut remaining = delta;
        for k in (first..=last).rev() {
            let g = match &segs[k] {
                Segment::Gap(g) => g.clone(),
                Segment::Clip(_)
                | Segment::Transition(_)
                | Segment::Text(_)
                | Segment::Adjustment(_) => {
                    unreachable!("region is gaps")
                }
            };
            let dur = g.duration;
            if dur > remaining {
                ops.push(EditOp::Replace {
                    track: ti,
                    index: k,
                    before: Segment::Gap(g.clone()),
                    after: Segment::Gap(Gap {
                        duration: dur - remaining,
                    }),
                });
                break;
            }
            ops.push(EditOp::Remove {
                track: ti,
                index: k,
                segment: Segment::Gap(g),
            });
            remaining -= dur;
        }
    }
    ops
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
/// the followers slide left.
pub fn ripple_gap_in_on(
    project: &Project,
    track: usize,
    playhead: f64,
) -> Result<Batch, EditError> {
    let t = snap(project, playhead)?;
    let (ti, first, last, rs, _re) = gap_region_at(project, track, &t)?;
    let delta = t - rs;
    if delta <= Seconds::from_integer(0) {
        return Err(EditError::NothingToTrim(stamp(project, &t)));
    }
    let ops = shrink_gap_region(
        ti,
        &track_at(project, ti)?.segments,
        first,
        last,
        delta,
        true,
    );
    let batch = Batch {
        ops,
        desc: format!("ripple trim gap in to {}", stamp(project, &t)),
        ..Batch::default()
    };
    planned_removal(project, ti, batch, Some(rs))
}

/// `o`/`O` on a gap: ripple-trim the region's out-edge, the mirror of
/// `ripple_gap_in`.
pub fn ripple_gap_out_on(
    project: &Project,
    track: usize,
    playhead: f64,
) -> Result<Batch, EditError> {
    let t = snap(project, playhead)?;
    let (ti, first, last, _rs, re) = gap_region_at(project, track, &t)?;
    let delta = re - t;
    if delta <= Seconds::from_integer(0) {
        return Err(EditError::NothingToTrim(stamp(project, &t)));
    }
    let ops = shrink_gap_region(
        ti,
        &track_at(project, ti)?.segments,
        first,
        last,
        delta,
        false,
    );
    let batch = Batch {
        ops,
        desc: format!("ripple trim gap out to {}", stamp(project, &t)),
        ..Batch::default()
    };
    planned_removal(project, ti, batch, Some(t))
}
