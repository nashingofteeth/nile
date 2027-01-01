//! The timeline: tracks of sequential segments — clips and gaps.
//!
//! A track is a *sequence*: segments play back-to-back, and a clip's
//! start is DERIVED (the sum of the durations before it). Overlaps are
//! unrepresentable; gaps — leading, interior, trailing — are ordinary
//! segments, not special state. Removing a segment IS a ripple; replacing
//! a clip with a gap IS "leave a gap".

use thiserror::Error;

use crate::time::format_seconds;

/// Why a timeline operation or validation failed.
#[derive(Debug, Error)]
#[rustfmt::skip] pub enum TimelineError {
    /// The timeline has no video track.
    #[error("no video track in timeline")]
    NoVideoTrack,
    /// No clip with that id on any track.
    #[error("clip #{0} not found")]
    ClipNotFound(u32),
    /// No segment at that 0-based index in the track.
    #[error("no segment at index {0}")]
    SegmentNotFound(usize),
    /// The timeline's invariants are broken; the string says how.
    #[error("timeline corrupt: {0}")]
    Corrupt(String),
    /// A track exceeds [`MAX_TIMELINE_SECONDS`].
    #[error("a track is {len} s long — the timeline limit is {limit} s")]
    TooLong { /** The offending length. */ len: String, /** The limit, in seconds. */ limit: i64 },
}

mod adjustment;
mod crop;
mod effects;
mod geometry;
mod keyframe;
mod model;
mod nested;
mod text;
mod track;

pub use adjustment::AdjustmentSegment;
#[cfg(test)]
use crop::keyed_passes;
pub use crop::{
    CropPass, checked_crop_passes_at, crop_passes, crop_passes_at, window_size_pixels,
    window_start_pixels,
};
pub use effects::{Ease, Effect};
pub use geometry::EffectGeometry;
pub use keyframe::{
    CROP_RUNGS, CropKey, CropWindow, EQ_TEMPERATURE_MAX, EQ_TEMPERATURE_MIN,
    EQ_TEMPERATURE_NEUTRAL, EqKey, EqParams, ImageMatteChannel, ImageMatteKey, ImageMatteParams,
    Keyframe, LutKey, LutParams, MATTE_FEATHER_DEFAULT, MatteKey, MatteParams, OffsetKey,
    OffsetParams, ResolvedEffect, ScaleKey, ScaleParams,
};
pub use model::{
    Clip, Gap, Segment, Transition, TransitionKind, TransitionSource, checked_offset_of_source,
    checked_source_span, checked_source_time, clip_position, clip_source_span, offset_of_source,
    source_time,
};
pub use nested::NestedSequence;
pub use text::{MAX_TEXT_BYTES, Rgb, TextAlign, TextPosition, TextSegment, TextStyle};
pub use track::{Timeline, Track, TrackKind};

/// The longest timeline we accept, in seconds — a day. Not a workflow
/// limit (nobody edits a day): it is the guard that keeps duration sums
/// (i64 rationals) from overflowing, which wraps a track's length
/// negative in release builds and panics in debug ones.
pub const MAX_TIMELINE_SECONDS: i64 = 24 * 60 * 60;

/// Format helper re-exported for op descriptions.
#[allow(unused_imports)]
use format_seconds as _fmt_unused;

#[cfg(test)]
mod tests;
