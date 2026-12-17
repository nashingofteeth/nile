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

use super::{Batch, RemovedSpan};

pub(super) use absorb::{trim_or_absorb_head, trim_or_absorb_tail};
pub use blend::{trim_at_on, trim_at_on_plan};
pub use edge::{trim_in, trim_in_on, trim_in_on_plan, trim_out, trim_out_on, trim_out_on_plan};
pub use gap::{
    is_gap_at, is_gap_at_on, ripple_gap_in, ripple_gap_in_on, ripple_gap_out, ripple_gap_out_on,
};
pub use ripple::{
    trim_in_ripple, trim_in_ripple_on, trim_in_ripple_on_plan, trim_out_ripple, trim_out_ripple_on,
    trim_out_ripple_on_plan,
};
pub use target::{trim_segment_on, trim_segment_on_plan};

/// A trim's planned batch and the timeline span the trim addresses. The span
/// is resolved with the edit's own intent, before suffix matching could
/// mistake a head trim for a tail trim.
pub struct TrimPlan {
    /// The ops the trim will apply.
    pub batch: Batch,
    /// The `[start, end)` span the trim removes on the edited track, when the
    /// route addresses one; a trim that leaves a gap still reports it, and
    /// the sync planner ignores it when the track length did not change.
    pub removed: Option<RemovedSpan>,
}
