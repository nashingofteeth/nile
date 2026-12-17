//! Sync planning for edits on the base video track — the master sequence.
//!
//! A length change there shifts or removes the same span on every other
//! track. Planning lives apart from the executor because it is a small pure
//! algorithm (snapshot the track, diff its prefix sums) with its own error
//! classification, and tests exercise it without a history or a register.

use crate::edit::{self, EditError, EditOp, History, RemovedSpan, TimelineShift};
use crate::project::{Project, ProjectError};
use crate::time::{Seconds, checked_sub, grid_time, secs_f64};
use crate::timeline::{MAX_TIMELINE_SECONDS, Segment, Track, TrackKind};

use super::super::{Outcome, track_label};
use super::apply_shifted;

/// Whether `track` is the first video track — the timeline's master
/// sequence. Only inserts there ripple the other tracks; overlays and audio
/// beds stay where they were put.
pub(super) fn is_base_video_track(project: &Project, track: usize) -> bool {
    project
        .timeline
        .tracks
        .iter()
        .position(|t| t.kind == TrackKind::Video)
        == Some(track)
}

/// The shift a base-track edit causes on every other track: the old timeline
/// position where the track's length changes and the signed delta. Comparing
/// exact segment snapshots absorbs transition-handle restoration: the net
/// delta is what followers move by.
pub(crate) fn track_shift(
    old: &Track,
    new: &Track,
) -> Result<Option<(Seconds, Seconds)>, EditError> {
    let mut prefix = 0;
    while prefix < old.segments.len()
        && prefix < new.segments.len()
        && old.segments[prefix] == new.segments[prefix]
    {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old.segments.len().saturating_sub(prefix)
        && suffix < new.segments.len().saturating_sub(prefix)
        && old.segments[old.segments.len() - 1 - suffix]
            == new.segments[new.segments.len() - 1 - suffix]
    {
        suffix += 1;
    }
    // The old track is validated, but the edit's intermediate `new` track may
    // hold a prefix sum that the exact rational can't represent (a one-frame
    // transition at an extreme fps). Refuse the whole edit with a typed
    // `TooLong` instead of panicking inside `Ratio`.
    let precise = || EditError::TooLong(MAX_TIMELINE_SECONDS);
    let old_end = old
        .checked_start_of(old.segments.len() - suffix)
        .ok_or_else(precise)?;
    let new_end = new
        .checked_start_of(new.segments.len() - suffix)
        .ok_or_else(precise)?;
    let delta = checked_sub(&new_end, &old_end).ok_or_else(precise)?;
    if delta == Seconds::from_integer(0) {
        Ok(None)
    } else {
        Ok(Some((old_end, delta)))
    }
}

/// Classify a sync-planning error. A missing clip id is fatal — the base edit
/// already committed to a split, so skipping it would land a half-synced
/// timeline. Any other unrepresentable boundary just leaves that track local.
fn sync_error(error: EditError, skip: impl FnOnce(&EditError) -> String) -> SyncError {
    if matches!(&error, EditError::Project(ProjectError::IdExhausted(..))) {
        SyncError::Fatal(error)
    } else {
        SyncError::Skip(skip(&error))
    }
}

/// Shift every other track by the base edit's delta. Growth inserts a gap at
/// `start`; shrink removes `[start, end)`.
fn shift_other_tracks(
    project: &Project,
    except: usize,
    start: Seconds,
    end: Seconds,
    growth: bool,
    delta: Seconds,
    next_id: &mut Option<u32>,
) -> Result<Vec<EditOp>, SyncError> {
    if growth {
        return edit::ripple_other_tracks(project, except, secs_f64(&start), delta, next_id)
            .map_err(|e| sync_error(e, |e| e.to_string()));
    }
    let mut ops = Vec::new();
    for (ti, tr) in project.timeline.tracks.iter().enumerate() {
        if ti == except || !tr.sync || tr.segments.is_empty() || tr.end() <= start {
            continue;
        }
        let batch = edit::remove_span_on(project, ti, start, end, next_id).map_err(|e| {
            let label = track_label(project, ti);
            sync_error(e, |e| format!("{label}: {e}"))
        })?;
        ops.extend(batch.ops);
    }
    Ok(ops)
}

/// Why the base edit's sync ripple could not be planned. `Skip` is the
/// documented "that track stays local" case (a boundary a sync can't cut);
/// `Fatal` means the edit's own length is not representable exactly, so the
/// whole edit is refused with a typed error rather than landing half-applied.
enum SyncError {
    Skip(String),
    Fatal(EditError),
}

/// The old-base point where growth actually starts, read from the batch's
/// first structural op. An inserted segment lands at the old boundary there;
/// a growing gap grows at its old end. `None` means the batch's first change
/// is inside a clip (a split/paste), where only the caller's hint knows the
/// offset — the suffix diff would point at the wrong boundary.
fn structural_growth_point(old: &Track, batch: &edit::Batch) -> Option<Seconds> {
    for op in &batch.ops {
        match op {
            edit::EditOp::Insert { index, .. } => return Some(old.start_of(*index)),
            edit::EditOp::Replace {
                index,
                before,
                after,
                ..
            } if before != after => {
                return match (before, after) {
                    (Segment::Gap(before), Segment::Gap(after)) => {
                        // A rippled insert grows the gap at its old end.
                        (after.duration > before.duration)
                            .then(|| old.start_of(*index) + before.duration)
                    }
                    (before, Segment::Gap(_)) if !matches!(before, Segment::Gap(_)) => {
                        // An insert-before splits a clip into [gap, tail].
                        Some(old.start_of(*index))
                    }
                    _ => None,
                };
            }
            edit::EditOp::Replace { .. } => {}
            edit::EditOp::Remove { .. } => return None,
        }
    }
    None
}

/// The sync result for one base-track batch: the other-track ops, the
/// structural timeline shift (also consumed by sequence markers), and an
/// optional skip notice when a follower track could not be shifted.
pub(super) struct SyncPlan {
    /// Ops to add to the base batch.
    pub ops: Vec<EditOp>,
    /// The timeline span the base edit actually inserted or removed.
    pub shift: Option<TimelineShift>,
    /// Why the other-track ripple was skipped, if it was.
    pub skipped: Option<String>,
}

impl SyncPlan {
    fn none() -> Self {
        Self {
            ops: Vec::new(),
            shift: None,
            skipped: None,
        }
    }

    fn from_ops(ops: Vec<EditOp>, shift: TimelineShift) -> Self {
        Self {
            ops,
            shift: Some(shift),
            skipped: None,
        }
    }

    fn skipped(shift: Option<TimelineShift>, reason: String) -> Self {
        Self {
            ops: Vec::new(),
            shift,
            skipped: Some(reason),
        }
    }
}

/// Compute the sync plan for a base-track batch. The structural growth point
/// (an inserted segment or a gap growing at its old end) wins; `growth_at` is
/// only the fallback when the first change is inside a clip (extend's armed
/// edge, a split/paste). `shrink_span` overrides the removed span for trims
/// and ripple deletes: the addressed clip/gap/head or tail is known when the
/// edit is planned, but suffix matching can point at the other end of a
/// shortened clip (or misread a boundary blend that restores a handle).
fn sync_ops(
    project: &Project,
    track: usize,
    batch: &edit::Batch,
    growth_at: Option<f64>,
    shrink_span: Option<RemovedSpan>,
) -> Result<SyncPlan, EditError> {
    let Some(old) = project.timeline.track(track) else {
        return Ok(SyncPlan::skipped(
            None,
            format!("track {} not found", track + 1),
        ));
    };
    let mut after = project.clone();
    for op in &batch.ops {
        if let Err(e) = op.apply(&mut after) {
            return Ok(SyncPlan::skipped(None, e.to_string()));
        }
    }
    // Plan from the *clamped* base: a paste past the media end, or one the
    // frame clamp drops, must ripple the length the base actually got — not
    // the payload's nominal length.
    edit::clamp_project(&mut after);
    let Some(new) = after.timeline.track(track) else {
        return Ok(SyncPlan::skipped(
            None,
            format!("track {} not found", track + 1),
        ));
    };
    let Some((at, delta)) = track_shift(old, new)? else {
        return Ok(SyncPlan::none());
    };
    let zero = Seconds::from_integer(0);
    let mut next = after.next_clip_id().ok();
    if delta > zero {
        // Prefer the batch's structural point: an insert at a blend's far
        // edge belongs at the blend start, and a gap that absorbs it grows at
        // its old end. The raw `--at`/armed-edge hint is only for a change
        // whose first op is inside a clip (the split-inside-a-clip fallback).
        let start = structural_growth_point(old, batch)
            .or_else(|| growth_at.map(|g| grid_time(project.fps.as_ref(), g)))
            .unwrap_or(at);
        let shift = TimelineShift::Insert { at: start, delta };
        return match shift_other_tracks(project, track, start, start, true, delta, &mut next) {
            Ok(ops) => Ok(SyncPlan::from_ops(ops, shift)),
            Err(SyncError::Skip(reason)) => Ok(SyncPlan::skipped(Some(shift), reason)),
            Err(SyncError::Fatal(e)) => Err(e),
        };
    }
    // Shrink: when the edit names its exact span, use both ends (a trim's
    // addressed edge, a boundary blend restored, folded, or swallowed with a
    // range); otherwise the suffix diff gives it.
    let (start, end) = match shrink_span {
        Some(span) => (span.start, span.end),
        None => (at + delta, at),
    };
    let start = if start < zero { zero } else { start };
    let shift = TimelineShift::Remove { start, end };
    match shift_other_tracks(project, track, start, end, false, delta, &mut next) {
        Ok(ops) => Ok(SyncPlan::from_ops(ops, shift)),
        Err(SyncError::Skip(reason)) => Ok(SyncPlan::skipped(Some(shift), reason)),
        Err(SyncError::Fatal(e)) => Err(e),
    }
}

/// Plan the other-track ops for a base batch that the caller will add to the
/// same undo entry (the paste paths build their batch before applying).
/// `skip` is reported as a notice instead of an error.
pub(super) fn plan_sync(
    project: &Project,
    track: usize,
    batch: &edit::Batch,
    growth_at: Option<f64>,
) -> Result<SyncPlan, EditError> {
    if !is_base_video_track(project, track) {
        return Ok(SyncPlan::none());
    }
    sync_ops(project, track, batch, growth_at, None)
}

/// Apply a batch, extending it with the other-track shift when the target is
/// the base video track. A sync that cannot be expressed (a transition
/// boundary on another track) leaves that track local and says so; the base
/// edit still lands.
pub(super) fn apply_synced(
    project: &mut Project,
    history: &mut History,
    track: usize,
    batch: edit::Batch,
    from: f64,
    growth_at: Option<f64>,
) -> Result<Outcome, EditError> {
    apply_synced_with_span(project, history, track, batch, from, growth_at, None)
}

/// [`apply_synced`] with an explicit removed span for a ripple delete or
/// trim; every other caller derives the span from the batch (`track_shift`).
pub(super) fn apply_synced_with_span(
    project: &mut Project,
    history: &mut History,
    track: usize,
    mut batch: edit::Batch,
    from: f64,
    growth_at: Option<f64>,
    shrink_span: Option<RemovedSpan>,
) -> Result<Outcome, EditError> {
    let mut shift = None;
    if is_base_video_track(project, track) {
        let plan = sync_ops(project, track, &batch, growth_at, shrink_span)?;
        batch.ops.extend(plan.ops);
        shift = plan.shift;
        if let Some(reason) = plan.skipped {
            batch.desc.push_str(&format!(" — sync skipped: {reason}"));
        }
    }
    apply_shifted(project, history, batch, from, shift)
}
