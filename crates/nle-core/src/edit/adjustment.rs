//! Adjustment layer edits: add a transparent effect layer by rippling it in
//! with an empty effect stack. Trims, splits, deletes, yanks and pastes ride
//! the shared segment paths; effects use the shared clip/segment id helpers.

use crate::project::Project;
use crate::time::Seconds;
use crate::timeline::{AdjustmentSegment, Segment, TrackKind};

use super::util::{snap, stamp, track_at};
use super::{Batch, EditError};

/// Insert an adjustment layer of `duration` at `at` on video `track`,
/// rippling the track like any other insert. The layer starts with an empty
/// effect stack and gets a fresh id from the shared segment id space.
pub fn add_adjustment_on(
    project: &Project,
    track: usize,
    at: f64,
    duration: Seconds,
) -> Result<Batch, EditError> {
    let tr = track_at(project, track)?;
    if tr.kind != TrackKind::Video {
        return Err(EditError::AdjustmentNeedsVideo);
    }
    let segment = AdjustmentSegment {
        id: 0,
        duration,
        effects: Vec::new(),
    };
    if let Some(why) = segment.validation_error() {
        return Err(EditError::InvalidAdjustment(why));
    }
    let t = snap(project, at)?;
    let mut batch = super::insert_segments_on(project, track, at, &[Segment::Adjustment(segment)])?;
    batch.desc = format!("add adjustment at {}", stamp(project, &t));
    Ok(batch)
}
