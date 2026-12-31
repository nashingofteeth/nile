//! Text actions: add a rendered title on a video track and edit one in place.

use crate::edit::{self, EditError, History};
use crate::project::Project;
use crate::time::{Seconds, checked_frames_to_seconds, secs_f64};
use crate::timeline::{MAX_TIMELINE_SECONDS, TextStyle};

use super::super::{Action, Outcome, Target, TextLen};
use super::ops::segment_index_at;
use super::{apply, apply_synced, resolve_track};

/// Dispatch the two text catalog actions (called from the executor's single
/// arm so `run_action` stays within its measured size).
pub(super) fn run(
    project: &mut Project,
    history: &mut History,
    action: &Action,
    from: f64,
) -> Result<Outcome, EditError> {
    match action {
        Action::AddText {
            track,
            at,
            len,
            text,
            style,
        } => add(project, history, *track, *at, *len, text, style, from),
        Action::SetText {
            track,
            target,
            text,
            style,
        } => set(project, history, *track, *target, text, style, from),
        _ => unreachable!("text::run handles only AddText and SetText"),
    }
}

/// Add a text segment of the resolved length at `at`. The length is snapped
/// to the project's frame grid (frames or seconds), and the insert ripples
/// the base-track sync like any other length-changing edit.
#[allow(clippy::too_many_arguments)]
pub(super) fn add(
    project: &mut Project,
    history: &mut History,
    track: usize,
    at: f64,
    len: TextLen,
    text: &str,
    style: &TextStyle,
    from: f64,
) -> Result<Outcome, EditError> {
    let fps = project.fps.ok_or(EditError::NoFps)?;
    let frames = match len {
        TextLen::Frames(n) => n,
        TextLen::Seconds(s) => (s * secs_f64(&fps)).round() as i64,
    };
    if frames < 1 {
        return Err(EditError::InvalidText(
            "a text needs at least one frame".to_string(),
        ));
    }
    let duration =
        checked_frames_to_seconds(frames, fps).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    if duration > Seconds::from_integer(MAX_TIMELINE_SECONDS) {
        return Err(EditError::TooLong(MAX_TIMELINE_SECONDS));
    }
    let batch = edit::add_text_on(
        project,
        track,
        at,
        duration,
        text.to_string(),
        style.clone(),
    )?;
    apply_synced(project, history, track, batch, from)
}

/// Edit text segment `target`'s content and style.
pub(super) fn set(
    project: &mut Project,
    history: &mut History,
    track: usize,
    target: Target,
    text: &str,
    style: &TextStyle,
    from: f64,
) -> Result<Outcome, EditError> {
    let ti = resolve_track(project, track, target)?;
    let (index, _) = segment_index_at(project, ti, target)?;
    let batch = edit::set_text_on(project, ti, index, text.to_string(), style.clone())?;
    apply(project, history, batch, from)
}
