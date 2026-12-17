//! Transition actions: add a blend at a cut, or retime the one already
//! there. The blend owns the frames on both sides of the seam, so the
//! playhead lands on its midpoint instead of an edge.

use crate::edit::{self, EditError, History, RemovedSpan};
use crate::project::Project;
use crate::time::{
    Seconds, checked_add, checked_frames_to_seconds, checked_sub, frame_of, secs_f64,
};
use crate::timeline::{MAX_TIMELINE_SECONDS, Segment, TransitionKind, TransitionSource};

use super::super::{Outcome, TransitionLen};
use super::apply_synced_with_span;

/// Add or retime a blend at `at` on `track`.
pub(super) fn run(
    project: &mut Project,
    history: &mut History,
    track: usize,
    at: f64,
    kind: TransitionKind,
    len: TransitionLen,
    from: f64,
) -> Result<Outcome, EditError> {
    let fps = project.fps.ok_or(EditError::NoFps)?;
    let existing = edit::transition_at(project, track, at)?;
    let Some((_, transition, start)) = existing else {
        // No blend at the position: frames/dur add one; a rate can
        // only retime an existing blend. The saturating cast (a
        // `--dur 1e300` → `i64::MAX` frame count) is refused by
        // `transition_frames` before any rational math runs.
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
        let seam = edit::snap_time(project, at)?;
        let clip_pair = clip_pair_seam(project, track, seam);
        // `add_transition` ids the blend with the next segment id;
        // keep it so the playhead can land in the new blend below.
        let blend_id = project.next_clip_id()?;
        let batch = edit::add_transition(project, track, at, kind, dur)?;
        // A clip↔clip blend takes `dur` off the incoming clip's head at the
        // old seam; fan out a fade keeps the timeline length unchanged.
        let shrink_span = if clip_pair {
            let end = checked_add(&seam, &dur).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            Some(RemovedSpan::new(seam, end))
        } else {
            None
        };
        let mut out =
            apply_synced_with_span(project, history, track, batch, from, None, shrink_span)?;
        land_on_blend(project, track, blend_id, &mut out);
        return Ok(out);
    };
    // An existing blend is retimed; its kind stays.
    let requested = match len {
        TransitionLen::Frames(n) => n,
        TransitionLen::Seconds(s) => {
            if s.is_finite() {
                (s * secs_f64(&fps)).round() as i64
            } else {
                0
            }
        }
        TransitionLen::Percent(p) => {
            if !p.is_finite() || p <= 0.0 {
                return Err(EditError::BadSpeed(format!("{p}")));
            }
            let old_frames = (transition.dur * fps).round().to_integer();
            ((old_frames as f64 * 100.0 / p).round() as i64).max(1)
        }
    };
    let dur = transition_frames(requested, &fps)?;
    let blend_id = transition.id;
    let Some(batch) = edit::retime_transition_on(project, track, at, dur)? else {
        return Ok(Outcome {
            desc: "transition unchanged".to_string(),
            changed: false,
            playhead: None,
        });
    };
    let old_end =
        checked_add(&start, &transition.dur).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let clip_pair = matches!(transition.a, TransitionSource::Clip { .. })
        && matches!(transition.b, TransitionSource::Clip { .. });
    let (growth_at, shrink_span) = if clip_pair && dur > transition.dur {
        // Growing a two-clip blend gives back visible time at the incoming
        // clip's head, from the old blend end.
        let extra =
            checked_sub(&dur, &transition.dur).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
        let end = checked_add(&old_end, &extra).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
        (None, Some(RemovedSpan::new(old_end, end)))
    } else if clip_pair && dur < transition.dur {
        // Shrinking it inserts visible time at the old blend end.
        (Some(secs_f64(&old_end)), None)
    } else {
        (None, None)
    };
    let mut out =
        apply_synced_with_span(project, history, track, batch, from, growth_at, shrink_span)?;
    land_on_blend(project, track, blend_id, &mut out);
    Ok(out)
}

/// Whether the seam at `t` has a clip on both sides — the case where adding a
/// blend shortens the timeline by its duration.
fn clip_pair_seam(project: &Project, track: usize, t: Seconds) -> bool {
    let Some(tr) = project.timeline.track(track) else {
        return false;
    };
    let Some(si) = tr.index_at(t) else {
        return false;
    };
    tr.start_of(si) == t
        && matches!(
            si.checked_sub(1).and_then(|i| tr.segments.get(i)),
            Some(Segment::Clip(_))
        )
        && matches!(tr.segments.get(si), Some(Segment::Clip(_)))
}

/// Park the playhead on the middle of blend `blend_id` after adding/retiming
/// it: the cut it covers is the overlap point, not either edge.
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
