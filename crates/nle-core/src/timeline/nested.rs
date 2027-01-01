//! Nested sequences: a segment that plays a trim window of another sequence
//! in the same project.
//!
//! The segment is a reference plus a source window `[sequence_in,
//! sequence_out)` into the target sequence's timeline, exactly like a clip's
//! source window. It carries no picture of its own yet: validation rejects a
//! dangling, self or cyclic reference and a window outside the target
//! timeline; rendering/export paths refuse it with a typed error rather than
//! silently painting black.

use serde::{Deserialize, Serialize};

use crate::edit::EditError;
use crate::time::{Seconds, checked_add, checked_sub};

/// A nested-sequence segment on a parent track. Its `id` shares the parent
/// sequence's segment id space; `sequence` names a `Project.sequences` entry
/// whose own segment ids stay in that sequence's id space.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NestedSequence {
    /// Segment id, unique within the parent sequence.
    pub id: u32,
    /// Id of the referenced sequence.
    pub sequence: u32,
    /// Start of the played window in the referenced sequence's timeline.
    #[serde(with = "crate::time::rational_ser")]
    pub sequence_in: Seconds,
    /// End of the played window in the referenced sequence's timeline.
    #[serde(with = "crate::time::rational_ser")]
    pub sequence_out: Seconds,
}

impl NestedSequence {
    /// A nested segment playing `[sequence_in, sequence_out)` of `sequence`.
    pub fn new(id: u32, sequence: u32, sequence_in: Seconds, sequence_out: Seconds) -> Self {
        Self {
            id,
            sequence,
            sequence_in,
            sequence_out,
        }
    }

    /// The timeline span occupied on the parent track.
    pub fn duration(&self) -> Seconds {
        self.checked_duration()
            .expect("nested sequence duration needs a validated positive window")
    }

    /// [`Self::duration`] with checked arithmetic: a hostile pair whose
    /// subtraction overflows returns `None` instead of panicking.
    pub(crate) fn checked_duration(&self) -> Option<Seconds> {
        checked_sub(&self.sequence_out, &self.sequence_in)
    }

    /// Why the window itself is invalid, or `None` when it is valid. The
    /// referenced sequence and its timeline length are checked by
    /// `Project::validate`, which owns the sequence table.
    pub fn validation_error(&self) -> Option<String> {
        let zero = Seconds::from_integer(0);
        if self.sequence_in < zero {
            return Some("nested sequence in-point is negative".to_string());
        }
        if self.sequence_out <= self.sequence_in {
            return Some("nested sequence has a non-positive window".to_string());
        }
        None
    }

    /// The sub-window `[offset, offset + len)` relative to this window.
    pub fn trimmed(&self, offset: Seconds, len: Seconds) -> Result<Self, EditError> {
        let start = checked_add(&self.sequence_in, &offset)
            .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
        let end = checked_add(&start, &len)
            .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
        if end > self.sequence_out {
            return Err(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS));
        }
        Ok(Self {
            sequence_in: start,
            sequence_out: end,
            ..self.clone()
        })
    }

    /// Left half of a cut at `cut` within this window: keeps the id.
    pub(crate) fn split_left_at(&self, cut: Seconds) -> Result<Self, EditError> {
        let end = checked_add(&self.sequence_in, &cut)
            .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
        Ok(Self {
            sequence_out: end,
            ..self.clone()
        })
    }

    /// Right half of a cut at `cut` within this window. Callers assign a
    /// fresh id.
    pub(crate) fn split_right_at(&self, cut: Seconds) -> Result<Self, EditError> {
        let start = checked_add(&self.sequence_in, &cut)
            .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
        Ok(Self {
            sequence_in: start,
            ..self.clone()
        })
    }
}
