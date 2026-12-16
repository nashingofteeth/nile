//! Semantic range replacement: swap a timeline interval for explicit clips,
//! gaps, text, transitions and their effects through the normal edit helpers.

use crate::action::Outcome;
use crate::edit::{self, Batch, EditError, EditOp, History};
use crate::project::Project;
use crate::time::{Seconds, format_seconds, frame_of, secs_f64};
use crate::timeline::Segment;

use super::validate_paste_segment;

/// Run `Action::ReplaceRange`. A simulated clone applies the engine's
/// remove-span then insert rules (split IDs, blend edges, clamping order) and
/// the live edit becomes one replace-track batch through `apply_synced`, so
/// sync ripples, source-tail clamping and undo history match every other
/// edit.
#[allow(clippy::too_many_arguments)]
pub(super) fn run(
    project: &mut Project,
    history: &mut History,
    track: usize,
    start: f64,
    end: f64,
    segments: &[Segment],
    from: f64,
) -> Result<Outcome, EditError> {
    let tr = project
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?;
    let start = edit::snap_time(project, start)?;
    let end = edit::snap_time(project, end)?;
    if start < Seconds::from_integer(0) || end < start {
        return Err(EditError::InvalidSegment(
            "replace range needs 0 <= start <= end".to_string(),
        ));
    }
    // Validate every explicit segment, including crop/effect keys, before
    // any clone work or history mutation.
    for segment in segments {
        validate_paste_segment(project, track, segment)?;
    }
    let before = tr.segments.clone();
    let mut simulated = project.clone();
    let track_end = simulated
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?
        .end();
    let remove_end = end.min(track_end);
    if start < remove_end {
        let mut next = simulated.next_clip_id().ok();
        let removal = edit::remove_span_on(&simulated, track, start, remove_end, &mut next)?;
        for op in &removal.ops {
            op.apply(&mut simulated)?;
        }
    }
    if !segments.is_empty() {
        let insertion =
            edit::insert_segments_on_explicit(&simulated, track, secs_f64(&start), segments)?;
        for op in &insertion.ops {
            op.apply(&mut simulated)?;
        }
    }
    let old_total = project
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?
        .end();
    let removed_len = if remove_end > start {
        remove_end - start
    } else {
        Seconds::from_integer(0)
    };
    // Plan the sync span from a clamped copy: a source tail pulled back to
    // EOF changes the real shrink/growth. The live batch still carries the
    // raw payload so History::apply's own clamp records the warnings.
    let mut clamped = simulated.clone();
    let _ = edit::clamp_project(&mut clamped);
    let new_total = clamped
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?
        .end();
    let delta = new_total - old_total;
    // A shrink removes the excess tail of the old interval from synced
    // tracks, not the suffix diff's arbitrary end when replacement split a
    // clip and changed its id. Growth inserts its extra time at the old
    // range's far edge, keeping follower material before that edge aligned.
    let shrink_span = (delta < Seconds::from_integer(0)).then(|| {
        let inserted_len = new_total - (old_total - removed_len);
        (start + inserted_len, remove_end)
    });
    let after = simulated
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?
        .segments
        .clone();
    if after == before {
        return Ok(Outcome {
            desc: "replace range: no change".to_string(),
            changed: false,
            playhead: None,
        });
    }
    let mut ops = Vec::with_capacity(before.len() + after.len());
    for (index, segment) in before.iter().enumerate().rev() {
        ops.push(EditOp::Remove {
            track,
            index,
            segment: segment.clone(),
        });
    }
    for (index, segment) in after.into_iter().enumerate() {
        ops.push(EditOp::Insert {
            track,
            index,
            segment,
        });
    }
    let desc = format!(
        "replaced {}..{} with {} segment(s)",
        format_seconds(&start),
        format_seconds(&end),
        segments.len()
    );
    let mut out = super::apply_synced_with_span(
        project,
        history,
        track,
        Batch { ops, desc },
        from,
        Some(secs_f64(&remove_end)),
        shrink_span,
    )?;
    if out.changed {
        out.playhead = Some(frame_of(project.fps.as_ref(), secs_f64(&start)));
    }
    Ok(out)
}

/// Run `Action::AnnotationRetarget`.
pub(super) fn retarget(
    project: &mut Project,
    history: &mut History,
    id: u32,
    anchor: &crate::annotation::Anchor,
    from: f64,
) -> Result<Outcome, EditError> {
    let sequence = project.active_id();
    let playhead = crate::time::frame_of(project.fps.as_ref(), from);
    let (desc, changed) =
        history.retarget_annotation(project, sequence, id, anchor.clone(), playhead)?;
    Ok(Outcome {
        desc,
        changed,
        playhead: None,
    })
}
