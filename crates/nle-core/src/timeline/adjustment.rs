//! Adjustment layers: transparent, asset-free video segments whose effect
//! stack applies to the composite of every unmuted video track below their
//! own track during their span.

use serde::{Deserialize, Serialize};

use super::Effect;
use crate::time::Seconds;

/// A transparent adjustment segment on a video track. It has no picture or
/// asset of its own; its effects apply to the lower-track composite over its
/// exact timeline span. Its id shares the sequence's segment id space.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AdjustmentSegment {
    /// Segment id, unique within the sequence.
    pub id: u32,
    /// Timeline length in exact seconds.
    #[serde(with = "crate::time::rational_ser")]
    pub duration: Seconds,
    /// The effect stack applied to the lower composite during this span.
    #[serde(default)]
    pub effects: Vec<Effect>,
}

impl AdjustmentSegment {
    /// Why the segment is invalid, or `None` when it is valid.
    pub fn validation_error(&self) -> Option<String> {
        if self.duration <= Seconds::from_integer(0) {
            return Some("adjustment has a non-positive duration".to_string());
        }
        if let Some(why) = self.effects.iter().find_map(Effect::validation_error) {
            return Some(why.to_string());
        }
        None
    }

    /// Move every keyed effect's authored origin after `removed` timeline
    /// seconds disappear from the head (negative grows it), so the surviving
    /// frames sample the same authored line.
    pub(crate) fn shift_key_origins(&mut self, removed: Seconds) {
        if removed == Seconds::from_integer(0) {
            return;
        }
        for effect in &mut self.effects {
            effect.shift_origin_if_keyed(removed);
        }
    }

    /// A slice starting `offset` seconds into this layer, of `len` seconds:
    /// key origins advance so the slice samples the same authored line.
    pub fn trimmed(&self, offset: Seconds, len: Seconds) -> Self {
        let mut piece = Self {
            duration: len,
            ..self.clone()
        };
        piece.shift_key_origins(offset);
        piece
    }

    /// The left half of a cut at span-local `cut`: same id/effects, shorter
    /// duration; key origins stay on the authored line.
    pub(crate) fn split_left_at(&self, cut: Seconds) -> Self {
        Self {
            duration: cut,
            ..self.clone()
        }
    }

    /// The right half of a cut at span-local `cut`: same id/effects, shorter
    /// duration, and key origins advanced onto the cut so both halves stay
    /// frame-identical to the uncut layer. Callers assign a fresh id.
    pub(crate) fn split_right_at(&self, cut: Seconds) -> Self {
        let mut right = Self {
            duration: self.duration - cut,
            ..self.clone()
        };
        right.shift_key_origins(cut);
        right
    }
}
