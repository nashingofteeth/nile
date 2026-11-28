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

use crate::project::Project;
use crate::time::Seconds;
use crate::timeline::Segment;

use super::{Batch, EditOp};

mod delete;
mod gap;
mod insert;
mod paste;
mod split;

pub use delete::{
    delete_clip_by_id, delete_clip_by_id_on, delete_clip_ripple_by_id, delete_clip_ripple_by_id_on,
    delete_range_on, delete_ripple, delete_ripple_on, delete_segment, delete_segment_on,
    delete_under, delete_under_on, trim_consume_target, trim_consume_target_on,
};
pub use gap::{insert_gap, insert_gap_on};
pub use insert::{insert_segments_on, remove_span_on, ripple_other_tracks};
pub use paste::{paste, paste_on, paste_ripple, paste_ripple_on};
pub use split::{split, split_on};

/// The rate a synthesized crop cut is frame-aligned to. A no-fps project
/// cannot export (`CompileError::NoFps`), so 30 only keeps planning total.
fn fps(project: &Project) -> Seconds {
    project.fps.unwrap_or_else(|| Seconds::from_integer(30))
}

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
    Batch { ops, desc }
}
