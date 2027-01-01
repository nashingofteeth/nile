//! Nested-sequence edits: insert a window into another sequence by rippling it
//! in. Splits, trims, deletes, yanks and pastes ride the shared segment paths.

use crate::project::Project;
use crate::time::Seconds;
use crate::timeline::{MAX_TIMELINE_SECONDS, NestedSequence, Segment};

use super::clamp_nested::checked_sequence_end;
use super::util::{snap, stamp, track_at};
use super::{Batch, EditError};

/// Insert a nested-sequence window `[sequence_in, sequence_out)` of
/// `sequence` at `at` on `track`, rippling the track like any other insert.
/// The segment gets a fresh id in the parent sequence's segment id space.
pub fn add_nested_on(
    project: &Project,
    track: usize,
    at: f64,
    sequence: u32,
    sequence_in: Seconds,
    sequence_out: Seconds,
) -> Result<Batch, EditError> {
    track_at(project, track)?;
    let segment = NestedSequence::new(0, sequence, sequence_in, sequence_out);
    validate_nested_payload(project, &segment)?;
    let t = snap(project, at)?;
    let mut batch = super::insert_segments_on(project, track, at, &[Segment::Sequence(segment)])?;
    batch.desc = format!("add nested sequence #{sequence} at {}", stamp(project, &t));
    Ok(batch)
}

/// Validate a nested segment supplied to an edit against the active sequence:
/// positive bounded window, existing non-self target whose timeline contains
/// the whole window. Edits always address the active sequence's track.
pub(crate) fn validate_nested_payload(
    project: &Project,
    nested: &NestedSequence,
) -> Result<(), EditError> {
    if let Some(why) = nested.validation_error() {
        return Err(EditError::InvalidNested(why));
    }
    if nested.sequence == project.active_id() {
        return Err(EditError::InvalidNested(
            "a sequence cannot nest itself".to_string(),
        ));
    }
    let target = project.sequence(nested.sequence).ok_or_else(|| {
        EditError::InvalidNested(format!("sequence #{} not found", nested.sequence))
    })?;
    let end = checked_sequence_end(target).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    if nested.sequence_out > end {
        return Err(EditError::InvalidNested(format!(
            "window ends after sequence #{}'s timeline",
            nested.sequence
        )));
    }
    Ok(())
}
