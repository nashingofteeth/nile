//! Deleting, splitting, pasting and gap insertion — the operations that
//! change a track's shape rather than its edges.
//!
//! A track is an append-only sequence, so every one of these is expressed as
//! Insert/Remove/Replace ops on its segment list; the ``_on`` forms take a
//! track index and the unsuffixed ones wrap the first video track.
//!
//! `split` cuts one clip, `gap` inserts empty space, `paste` overwrites or
//! ripples a yanked segment, `insert` places whole segments at a position,
//! and `delete` removes segments (including ranges and transition-aware
//! deletes).

use crate::timeline::Segment;

use super::{Batch, EditOp};

mod delete;
mod delete_under;
mod gap;
mod insert;
mod paste;
mod split;

pub(crate) use delete::removed_range_span;
pub use delete::{
    delete_clip_by_id_on, delete_clip_ripple_by_id_on, delete_range_on, delete_ripple_on,
    delete_segment_on,
};
pub use delete_under::{
    delete_clip_by_id, delete_clip_ripple_by_id, delete_ripple, delete_segment, delete_under,
    delete_under_on,
};
pub use gap::{insert_gap, insert_gap_on};
pub(crate) use insert::remove_span_on_reserving_lenient;
pub use insert::{
    insert_segments_on, insert_segments_on_explicit, remove_span_on, remove_span_on_reserving,
    ripple_other_tracks, ripple_other_tracks_skipping,
};
pub use paste::{
    paste, paste_on, paste_on_explicit, paste_ripple, paste_ripple_on, paste_ripple_on_explicit,
};
pub use split::{split, split_all, split_on};

/// Swap a whole track in one batch. Transition-aware deletes can change both
/// boundary neighbours, so a full before/after snapshot is simpler and less
/// error-prone than trying to splice every handle in place.
pub(super) fn replace_track_batch(
    track: usize,
    before: &[Segment],
    after: Vec<Segment>,
    desc: String,
) -> Batch {
    let mut ops = Vec::with_capacity(before.len() + after.len());
    for index in (0..before.len()).rev() {
        ops.push(EditOp::Remove {
            track,
            index,
            segment: before[index].clone(),
        });
    }
    for (index, segment) in after.into_iter().enumerate() {
        ops.push(EditOp::Insert {
            track,
            index,
            segment,
        });
    }
    Batch {
        ops,
        desc,
        ..Batch::default()
    }
}
