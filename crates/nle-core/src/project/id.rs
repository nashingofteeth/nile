//! Id allocation shared by every family (assets, groups, sequences,
//! annotations, clips and transitions).
//!
//! Legal ids are `1..=u32::MAX - 1`: `u32::MAX` is reserved, so `max + 1` can
//! never wrap into a valid id. A family allocator is [`next_id`] over its live
//! ids; paths that hand out several ids share an `Option<u32>` cursor through
//! [`take_id`], so two pieces can never share one.

use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::{Project, ProjectError};
use crate::timeline::Segment;

/// Why a user-supplied clip/transition id is not a legal segment identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum SegmentIdError {
    /// Ids start at 1; zero is the "fresh id" placeholder, never an address.
    #[error("clip/transition ids are 1-based, got 0")]
    Zero,
    /// `u32::MAX` is reserved so an allocator can never wrap into a valid id.
    #[error("clip/transition id {} is reserved", u32::MAX)]
    Reserved,
}

/// A validated clip/transition/segment id (`1..=u32::MAX - 1`).
///
/// Sharing the segment id space means `--clip N`/`--seg N` cannot confuse an
/// index with a stable id or address the reserved sentinel; the raw `u32`
/// remains the serialized model shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SegmentId(NonZeroU32);

impl SegmentId {
    /// Validate a raw id at the parse/CLI boundary.
    pub fn new(id: u32) -> Result<Self, SegmentIdError> {
        if id == 0 {
            return Err(SegmentIdError::Zero);
        }
        if id == u32::MAX {
            return Err(SegmentIdError::Reserved);
        }
        Ok(Self(NonZeroU32::new(id).expect("non-zero checked above")))
    }

    /// The raw id stored in the model and on the wire.
    pub fn get(self) -> u32 {
        self.0.get()
    }
}

/// An explicit linked-group id shared by clips on distinct tracks.
///
/// The newtype keeps "unlinked" (`None`) distinct from a stored `0` and makes
/// the model's link identity typed at every edit boundary. The raw value stays
/// the serialized shape (a positive integer).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LinkId(NonZeroU32);

impl LinkId {
    /// Wrap a raw positive id, rejecting zero and the reserved ceiling.
    pub fn new(id: u32) -> Option<Self> {
        NonZeroU32::new(id)
            .filter(|id| id.get() != u32::MAX)
            .map(Self)
    }

    /// The raw id stored in the model and on the wire.
    pub fn get(self) -> u32 {
        self.0.get()
    }
}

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
    if id == 0 {
        return Err(ProjectError::IdZero(family));
    }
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
                t.segments.iter().flat_map(|s| match s {
                    Segment::Clip(c) => vec![c.id],
                    Segment::Transition(t) => {
                        let mut ids = vec![t.id];
                        if let Some(owner) = t.a.owner() {
                            ids.push(owner);
                        }
                        if let Some(owner) = t.b.owner() {
                            ids.push(owner);
                        }
                        ids
                    }
                    Segment::Text(t) => vec![t.id],
                    Segment::Adjustment(a) => vec![a.id],
                    Segment::Sequence(n) => vec![n.id],
                    Segment::Gap(_) => Vec::new(),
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

    /// The next free link-group id in the active sequence.
    ///
    /// Link ids are allocated beside clip ids and share the same ceiling:
    /// `u32::MAX` is reserved. A project with no linked clips allocates `1`.
    pub fn next_link_id(&self) -> Result<LinkId, ProjectError> {
        let next = next_id(
            "link",
            self.timeline.tracks.iter().flat_map(|t| {
                t.segments.iter().filter_map(|s| match s {
                    Segment::Clip(c) => c.link.map(LinkId::get),
                    Segment::Gap(_)
                    | Segment::Transition(_)
                    | Segment::Text(_)
                    | Segment::Adjustment(_)
                    | Segment::Sequence(_) => None,
                })
            }),
        )?;
        LinkId::new(next).ok_or(ProjectError::IdExhausted("link", next))
    }

    /// Take the next link-group id from a shared cursor.
    pub fn take_link_id(next: &mut Option<u32>) -> Result<LinkId, ProjectError> {
        let id = take_id("link", next)?;
        LinkId::new(id).ok_or(ProjectError::IdExhausted("link", id))
    }
}
