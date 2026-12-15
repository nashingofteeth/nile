//! Id allocation shared by every family (assets, groups, sequences,
//! annotations, clips and transitions).
//!
//! Legal ids are `1..=u32::MAX - 1`: `u32::MAX` is reserved, so `max + 1` can
//! never wrap into a valid id. A family allocator is [`next_id`] over its live
//! ids; paths that hand out several ids share an `Option<u32>` cursor through
//! [`take_id`], so two pieces can never share one.

use super::{Project, ProjectError};
use crate::timeline::Segment;

/// The id after the highest in `ids`, reserving `u32::MAX`.
///
/// Legal ids are `1..=u32::MAX - 1`: `u32::MAX` is never assigned, so the
/// last representable id is `u32::MAX - 1` and the allocator refuses once it
/// is in use. `max + 1` would panic in debug and wrap in release;
/// `checked_add` makes both profiles refuse the same way, and the filter keeps
/// a successor from spilling into the reserved value.
pub(super) fn next_id(
    family: &'static str,
    ids: impl IntoIterator<Item = u32>,
) -> Result<u32, ProjectError> {
    let max = ids.into_iter().max().unwrap_or(0);
    max.checked_add(1)
        .filter(|next| *next != u32::MAX)
        .ok_or(ProjectError::IdExhausted(family, max))
}

/// Refuse an id at the ceiling before an allocator can add to it.
pub(super) fn id_has_room(family: &'static str, id: u32) -> Result<(), ProjectError> {
    if id == u32::MAX {
        return Err(ProjectError::IdExhausted(family, id));
    }
    Ok(())
}

/// Take the next id from a shared cursor, reserving `u32::MAX`.
///
/// `Some(id)` is the next free id; spending `u32::MAX - 1` leaves `None`
/// because its successor would be reserved. A `None` cursor is refused rather
/// than reused, so two pieces can never share an id. Every multi-id path
/// (clip allocation, derived expectation copies) shares this rule.
pub(super) fn take_id(family: &'static str, next: &mut Option<u32>) -> Result<u32, ProjectError> {
    let Some(id) = next.take().filter(|id| *id != u32::MAX) else {
        return Err(ProjectError::IdExhausted(family, u32::MAX - 1));
    };
    *next = id.checked_add(1).filter(|next| *next != u32::MAX);
    Ok(id)
}

impl Project {
    /// The next free clip/transition id in the active sequence.
    ///
    /// `u32::MAX` is reserved, so this refuses once `u32::MAX - 1` is in use.
    pub fn next_clip_id(&self) -> Result<u32, ProjectError> {
        next_id(
            "clip",
            self.timeline.tracks.iter().flat_map(|t| {
                t.segments.iter().filter_map(|s| match s {
                    Segment::Clip(c) => Some(c.id),
                    Segment::Transition(t) => Some(t.id),
                    Segment::Text(t) => Some(t.id),
                    Segment::Gap(_) => None,
                })
            }),
        )
    }

    /// Take the next clip/transition id from a shared cursor.
    ///
    /// Delegates to the family-generic cursor: spending `u32::MAX - 1` leaves
    /// `None` because `u32::MAX` is reserved. A `None` cursor is refused rather
    /// than reused, so two clips can never share an id. Callers planning several
    /// inserts against one project share the cursor.
    pub fn take_clip_id(next: &mut Option<u32>) -> Result<u32, ProjectError> {
        take_id("clip", next)
    }
}
