//! Adjustment actions: add a transparent effect layer on a video track.

use crate::edit::{self, EditError, History};
use crate::project::Project;
use crate::time::{Seconds, checked_frames_to_seconds, secs_f64};
use crate::timeline::MAX_TIMELINE_SECONDS;

use super::super::{AdjustmentLen, Outcome};
use super::apply_synced;

/// Add an adjustment layer of the resolved length at `at`. The length snaps
/// to the project's frame grid (frames or seconds), and the insert ripples
/// the base-track sync like any other length-changing edit.
pub(super) fn add(
    project: &mut Project,
    history: &mut History,
    track: usize,
    at: f64,
    len: AdjustmentLen,
    from: f64,
) -> Result<Outcome, EditError> {
    let fps = project.fps.ok_or(EditError::NoFps)?;
    let frames = match len {
        AdjustmentLen::Frames(n) => n,
        AdjustmentLen::Seconds(s) => (s * secs_f64(&fps)).round() as i64,
    };
    if frames < 1 {
        return Err(EditError::InvalidAdjustment(
            "an adjustment needs at least one frame".to_string(),
        ));
    }
    let duration =
        checked_frames_to_seconds(frames, fps).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    if duration > Seconds::from_integer(MAX_TIMELINE_SECONDS) {
        return Err(EditError::TooLong(MAX_TIMELINE_SECONDS));
    }
    let batch = edit::add_adjustment_on(project, track, at, duration)?;
    apply_synced(project, history, track, batch, from)
}
