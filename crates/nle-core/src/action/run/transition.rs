//! Transition actions: add a blend at a cut, or edit an existing blend in
//! place (kind and/or length). The blend owns the frames on both sides of the
//! seam, so the playhead lands on its midpoint instead of an edge.

use crate::edit::{self, EditError, History};
use crate::project::Project;
use crate::time::{Seconds, checked_frames_to_seconds, frame_of, secs_f64};
use crate::timeline::{MAX_TIMELINE_SECONDS, Segment, TransitionKind};

use super::super::{DEFAULT_TRANSITION_FRAMES, Outcome, TransitionLen};
use super::apply_synced;

/// Add a blend at `at` on `track`, or edit an existing one in place. Omitted
/// kind/length keep an existing blend's values and default a new blend to
/// dissolve / 12 frames.
pub(super) fn run(
    project: &mut Project,
    history: &mut History,
    track: usize,
    at: f64,
    kind: Option<TransitionKind>,
    len: Option<TransitionLen>,
    from: f64,
) -> Result<Outcome, EditError> {
    let fps = project.fps.ok_or(EditError::NoFps)?;
    let existing = edit::transition_at_on(project, track, at)?;
    let Some((_, transition, _start)) = existing else {
        // No blend at the position: frames/dur add one; a rate can
        // only retime an existing blend. The saturating cast (a
        // `--dur 1e300` → `i64::MAX` frame count) is refused by
        // `transition_frames` before any rational math runs.
        let kind = kind.unwrap_or(TransitionKind::Dissolve);
        let len = len.unwrap_or(TransitionLen::Frames(DEFAULT_TRANSITION_FRAMES));
        let requested = match len {
            TransitionLen::Frames(n) => n,
            TransitionLen::Seconds(s) => {
                if s.is_finite() {
                    (s * secs_f64(&fps)).round() as i64
                } else {
                    0
                }
            }
            TransitionLen::Percent(_) => {
                return Err(EditError::NoTransition(format!("{at} s")));
            }
        };
        let dur = transition_frames(requested, &fps)?;
        // `add_transition` ids the blend with the next segment id;
        // keep it so the playhead can land in the new blend below.
        let blend_id = project.next_clip_id()?;
        if let Some(plan) =
            super::linked::add_transition_plan(project, track, at, kind, dur, blend_id)?
        {
            let mut out = super::linked::apply_plan(project, history, plan, from)?;
            land_on_blend(project, track, blend_id, &mut out);
            return Ok(out);
        }
        let batch = edit::add_transition_on(project, track, at, kind, dur)?;
        let mut out = apply_synced(project, history, track, batch, from)?;
        land_on_blend(project, track, blend_id, &mut out);
        return Ok(out);
    };
    let dur = match len {
        None => None,
        Some(TransitionLen::Frames(n)) => Some(transition_frames(n, &fps)?),
        Some(TransitionLen::Seconds(s)) => {
            let requested = if s.is_finite() {
                (s * secs_f64(&fps)).round() as i64
            } else {
                0
            };
            Some(transition_frames(requested, &fps)?)
        }
        Some(TransitionLen::Percent(p)) => {
            if !p.is_finite() || p <= 0.0 {
                return Err(EditError::BadSpeed(format!("{p}")));
            }
            let old_frames = (transition.dur * fps).round().to_integer();
            let requested = ((old_frames as f64 * 100.0 / p).round() as i64).max(1);
            Some(transition_frames(requested, &fps)?)
        }
    };
    let blend_id = transition.id;
    let retimed = dur.is_some_and(|dur| dur != transition.dur);
    if let Some(plan) = super::linked::edit_transition_plan(project, track, at, kind, dur)? {
        let mut out = super::linked::apply_plan(project, history, plan, from)?;
        if retimed {
            land_on_blend(project, track, blend_id, &mut out);
        }
        return Ok(out);
    }
    let Some(batch) = edit::edit_transition_on(project, track, at, kind, dur)? else {
        return Ok(Outcome {
            desc: "transition unchanged".to_string(),
            changed: false,
            playhead: None,
        });
    };
    let mut out = apply_synced(project, history, track, batch, from)?;
    if retimed {
        land_on_blend(project, track, blend_id, &mut out);
    }
    Ok(out)
}

/// Park the playhead on the middle of blend `blend_id` after adding it or
/// changing its length: the cut it covers is the overlap point, not either
/// edge. Kind-only edits keep the playhead where it was.
fn land_on_blend(project: &Project, track: usize, blend_id: u32, out: &mut Outcome) {
    if let Some(tr) = project.timeline.track(track)
        && let Some(i) = tr
            .segments
            .iter()
            .position(|s| matches!(s, Segment::Transition(t) if t.id == blend_id))
    {
        // The midpoint snaps to a frame; on a one-frame blend that lands a
        // frame *past* it (start + half a frame rounds up). Stay within the
        // blend: its last frame is the latest spot that still shows it.
        let fps = project.fps.as_ref();
        let start = secs_f64(&tr.start_of(i));
        let dur = secs_f64(&tr.segments[i].duration());
        let one_frame = fps.map_or(1.0, |f| 1.0 / secs_f64(f));
        let mid = (start + dur / 2.0).min(start + dur - one_frame);
        out.playhead = Some(frame_of(fps, mid));
    }
}

/// A saturating frame count divided by a non-integer fps would multiply
/// into overflow inside num-rational *before* `add_transition`'s own
/// "whole frames, at least one" check sees it: `--frames 2^63-1` panicked
/// the debug binary ("attempt to multiply with overflow") and wrapped into
/// a wrong-length blend in release. Land the request on the frame count
/// the percent form bounds, and refuse the range ends there.
pub(super) fn transition_frames(frames: i64, fps: &Seconds) -> Result<Seconds, EditError> {
    if frames < 1 {
        return Err(EditError::TooShort);
    }
    let limit = MAX_TIMELINE_SECONDS as f64 * secs_f64(fps);
    if frames as f64 > limit {
        return Err(EditError::TooLong(MAX_TIMELINE_SECONDS));
    }
    checked_frames_to_seconds(frames, *fps).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))
}
