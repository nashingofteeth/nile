//! Extend mode: arm one edge and move it past the neighbour. The planning
//! half (`plan_for_armed`) is pure; the apply half commits one `Batch`.

use crossterm::event::{KeyCode, KeyEvent};

use nle_core::Action;
use nle_core::time::{checked_add, checked_sub};
use nle_core::timeline::{
    Segment as TimelineSegment, Track, TransitionSource, checked_offset_of_source,
    checked_source_time,
};
use nle_core::{
    Armed, CommitKind, Edge, Project, Seconds, Target, clip_span, commit_batch, gap_span,
    plan_commit, resolve_armed,
};
#[cfg(test)]
use nle_core::{Batch, EditError};

use crate::mpv::Mpv;
use crate::preview;

use super::super::actions::run_action;
use super::super::jobs::start_preview;
use super::super::motion::{
    cut_points, half_frame, next_clip_start, next_cut, next_gap_start, prev_clip_start, prev_cut,
    prev_gap_start,
};
use super::super::{App, ExtendState, Mode, Pending, secs};
use super::count_digit;
/// Plan an extend-mode session: armed boundary, committable range,
/// material span for display, and preview parameters. Pure — the caller
/// realizes it with mpv IPC. Positions below are timeline seconds;
/// `hi == None` means unbounded (gap extension past the end).
pub(crate) struct ExtendPlan {
    pub(crate) track: usize,
    pub(crate) armed: Armed,
    pub(crate) edge_pos: f64,
    pub(crate) lo: f64,
    pub(crate) hi: Option<f64>,
    pub(crate) mat: Option<(f64, f64)>,
    pub(crate) preview: ExtendPreviewSpec,
}

pub(crate) enum ExtendPreviewSpec {
    /// Asset path + asset-relative start/length + exact timeline origin and
    /// clip rate (source seconds per timeline second).
    Clip {
        path: std::path::PathBuf,
        src_start: Seconds,
        length: Seconds,
        origin: Seconds,
        speed: Seconds,
    },
    Black {
        origin: Seconds,
    },
}

/// Exact timeline→monitor-clock (source seconds) mapping for an extend
/// preview whose clock zero sits at timeline `origin`: `(timeline - origin) ×
/// speed` through the model's checked rational helpers. f64 is touched only
/// at the mpv boundary.
pub(crate) fn preview_clock_at(origin: &Seconds, speed: &Seconds, timeline: f64) -> f64 {
    let zero = Seconds::from_integer(0);
    Seconds::approximate_float(timeline)
        .and_then(|t| checked_sub(&t, origin))
        .and_then(|offset| checked_source_time(zero, *speed, offset))
        .map_or(timeline, |clock| secs(&clock))
}

/// Exact monitor-clock→timeline mapping, the inverse of
/// [`preview_clock_at`]: `origin + clock / speed`.
pub(crate) fn preview_timeline_at(origin: &Seconds, speed: &Seconds, clock: f64) -> f64 {
    let zero = Seconds::from_integer(0);
    Seconds::approximate_float(clock)
        .and_then(|c| checked_offset_of_source(zero, *speed, c))
        .and_then(|offset| checked_add(origin, &offset))
        .map_or(clock, |timeline| secs(&timeline))
}

mod blend;
mod plan;
mod session;

pub(crate) use blend::*;
pub(crate) use plan::*;
pub(crate) use session::*;
