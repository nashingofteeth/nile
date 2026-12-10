//! Extend mode: arm one edge and move it past the neighbour. The planning
//! half (`plan_for_armed`) is pure; the apply half commits one `Batch`.

use crossterm::event::{KeyCode, KeyEvent};

use nle_core::Action;
use nle_core::timeline::{Segment as TimelineSegment, Track, TransitionSource};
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
    /// Asset path + asset-relative start/length + timeline origin.
    Clip {
        path: std::path::PathBuf,
        src_start: Seconds,
        length: Seconds,
        origin: f64,
        /// Source seconds per timeline second (the clip's rate).
        speed: f64,
    },
    Black {
        origin: f64,
    },
}

mod blend;
mod plan;
mod session;

pub(crate) use blend::*;
pub(crate) use plan::*;
pub(crate) use session::*;
