//! Trimming: move a clip edge or shrink a gap. A trim that shortens a clip
//! without a gap op ripples; a gap trim always ripples (see
//! docs/pitfalls/playhead.md). A clip is never deleted by a trim — at its
//! opposite edge the span clamps to one frame.
//!
//! The CLI and the single-track tests edit "the" video track. The thin
//! wrappers here (and in clip/extend) resolve the first video track and
//! delegate to the explicit `*_on` operations; the logic lives once.
//!
//! `edge` owns `i`/`o` on a clip, `gap` the gap-region trims and their
//! ripple-only forms, `blend` everything that touches a transition,
//! `ripple` the `I`/`O` shape, and `absorb` the straddled-neighbour helpers
//! the extend paths share.

mod absorb;
mod blend;
mod edge;
mod gap;
mod ripple;
mod target;

use super::{Batch, EditError, RemovedSpan, planned_removal};

pub(super) use absorb::{reconcile_boundary_side, trim_or_absorb_head, trim_or_absorb_tail};
pub use blend::trim_at_on;
pub use edge::{trim_in, trim_in_on, trim_out, trim_out_on};
pub(crate) use edge::{trim_in_at_on, trim_out_at_on};
pub use gap::{
    is_gap_at, is_gap_at_on, ripple_gap_in, ripple_gap_in_on, ripple_gap_out, ripple_gap_out_on,
};
pub use ripple::{trim_in_ripple, trim_in_ripple_on, trim_out_ripple, trim_out_ripple_on};
pub use target::trim_segment_on;

/// Finish a trim's plan: the structural diff places growth/shrink; a shrink
/// uses the exact span the trim geometry addressed (a gap's material cannot
/// tell its head from its tail in the two snapshots alone).
pub(super) fn finish_trim(
    project: &crate::project::Project,
    track: usize,
    batch: Batch,
    removed: Option<RemovedSpan>,
) -> Result<Batch, EditError> {
    planned_removal(project, track, batch, removed.map(|span| span.start))
}
