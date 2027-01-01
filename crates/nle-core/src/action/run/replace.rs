//! Semantic range replacement: swap a timeline interval for explicit clips,
//! gaps, text, transitions and their effects through the normal edit helpers.

use crate::action::Outcome;
use crate::edit::{self, Batch, EditError, EditOp, History, SyncPlan};
use crate::project::Project;
use crate::time::{Seconds, format_seconds, frame_of, secs_f64};
use crate::timeline::Segment;
use std::collections::HashSet;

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
    let remove_end = end.min(tr.end());
    // A blend is not a plain span: dropping or cutting one through a hard
    // remove would lose its borrowed handles. Refuse before mutation and let
    // the caller address the blend explicitly.
    if start < remove_end && overlaps_transition(tr, start, remove_end) {
        return Err(EditError::Transition);
    }
    // Reserve explicit payload ids so surviving split pieces do not steal one
    // before the insertion asks for it.
    let reserved = reserved_ids(segments);
    let before = tr.segments.clone();
    let mut simulated = project.clone();
    if start < remove_end {
        let mut next = simulated.next_clip_id().ok();
        let removal = edit::remove_span_on_reserving_lenient(
            &simulated, track, start, remove_end, &mut next, &reserved,
        )?;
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
    if let Some(edited) = simulated.timeline.track(track)
        && crate::project::check_track_transitions(&edited.segments).is_err()
    {
        return Err(EditError::Transition);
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
    let (sync, next_clip_id) =
        plan_replacement_sync(&simulated, track, old_total, start, remove_end, removed_len)?;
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
    let mut out = super::apply_synced(
        project,
        history,
        track,
        Batch {
            ops,
            desc,
            sync,
            next_clip_id,
        },
        from,
    )?;
    if out.changed {
        out.playhead = Some(frame_of(project.fps.as_ref(), secs_f64(&start)));
    }
    Ok(out)
}

/// Plan the sync span from a clamped copy: a source tail pulled back to EOF
/// changes the real shrink/growth. The live batch still carries the raw
/// payload so `History::apply`'s own clamp records the warnings.
fn plan_replacement_sync(
    simulated: &Project,
    track: usize,
    old_total: Seconds,
    start: Seconds,
    remove_end: Seconds,
    removed_len: Seconds,
) -> Result<(Option<SyncPlan>, Option<u32>), EditError> {
    let mut clamped = simulated.clone();
    let _ = edit::clamp_project(&mut clamped);
    let new_total = clamped
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?
        .end();
    let next_clip_id = clamped.next_clip_id().ok();
    let delta = new_total - old_total;
    let zero = Seconds::from_integer(0);
    let sync = if delta > zero {
        SyncPlan::new(remove_end, delta)
    } else if delta < zero {
        let inserted_len = new_total - (old_total - removed_len);
        SyncPlan::new(start + inserted_len, delta)
    } else {
        None
    };
    Ok((sync, next_clip_id))
}

fn overlaps_transition(track: &crate::timeline::Track, start: Seconds, end: Seconds) -> bool {
    track.segments.iter().enumerate().any(|(index, segment)| {
        matches!(segment, Segment::Transition(_))
            && track.start_of(index) < end
            && track.start_of(index) + segment.duration() > start
    })
}

fn reserved_ids(segments: &[Segment]) -> HashSet<u32> {
    let mut out = HashSet::new();
    for segment in segments {
        let mut reserve = |id: u32| {
            if id != 0 && id != u32::MAX {
                out.insert(id);
            }
        };
        match segment {
            Segment::Clip(c) => reserve(c.id),
            Segment::Transition(t) => {
                reserve(t.id);
                for side in [&t.a, &t.b] {
                    if let Some(owner) = side.owner() {
                        reserve(owner);
                    }
                }
            }
            Segment::Text(t) => reserve(t.id),
            Segment::Adjustment(a) => reserve(a.id),
            Segment::Sequence(n) => reserve(n.id),
            Segment::Gap(_) => {}
        }
    }
    out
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
