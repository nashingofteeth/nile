//! Sync planning for edits on the base video track — the master sequence.
//!
//! Every edit plans its own structural [`edit::SyncPlan`] from its before and
//! after track states. The action layer only expands that plan onto the other
//! synced tracks; it never re-infers the change point from a post-edit diff or
//! accepts caller-side span hints.

use std::collections::HashSet;

use crate::edit::{self, Batch, EditError, History, TimelineShift};
use crate::project::{Project, ProjectError};
use crate::time::{Seconds, secs_f64};
use crate::timeline::TrackKind;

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

/// Classify a sync-planning error. A missing clip id is fatal — the base edit
/// already committed to a split, so skipping it would land a half-synced
/// timeline. Any other unrepresentable boundary just leaves that track local.
fn sync_error(error: EditError, skip: impl FnOnce(&EditError) -> String) -> SyncError {
    // An unsplittable follower text cannot be silently left behind: refuse
    // the base edit before it lands so the tracks stay aligned.
    if matches!(
        &error,
        EditError::Project(ProjectError::IdExhausted(..)) | EditError::TextSplit
    ) {
        SyncError::Fatal(error)
    } else {
        SyncError::Skip(skip(&error))
    }
}

/// Shift every other track by the base edit's delta. Growth inserts a gap at
/// `start`; shrink removes `[start, end)`.
#[allow(clippy::too_many_arguments)]
fn shift_other_tracks(
    project: &Project,
    except: usize,
    start: Seconds,
    end: Seconds,
    growth: bool,
    delta: Seconds,
    next_id: &mut Option<u32>,
    skip: &HashSet<usize>,
) -> Result<Vec<edit::EditOp>, SyncError> {
    if growth {
        return edit::ripple_other_tracks_skipping(
            project,
            except,
            secs_f64(&start),
            delta,
            next_id,
            skip,
        )
        .map_err(|e| sync_error(e, |e| e.to_string()));
    }
    let mut ops = Vec::new();
    for (ti, tr) in project.timeline.tracks.iter().enumerate() {
        if ti == except
            || skip.contains(&ti)
            || !tr.sync
            || tr.segments.is_empty()
            || tr.end() <= start
        {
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

/// The sync result for one base-track batch: the other-track ops, the
/// structural timeline shift (also consumed by sequence markers), and an
/// optional skip notice when a follower track could not be shifted.
pub(super) struct SyncBatch {
    /// Ops to add to the base batch.
    pub ops: Vec<edit::EditOp>,
    /// The timeline span the base edit actually inserted or removed.
    pub shift: Option<TimelineShift>,
    /// Why the other-track ripple was skipped, if it was.
    pub skipped: Option<String>,
}

impl SyncBatch {
    fn none() -> Self {
        Self {
            ops: Vec::new(),
            shift: None,
            skipped: None,
        }
    }

    fn from_ops(ops: Vec<edit::EditOp>, shift: TimelineShift) -> Self {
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

/// Expand the base batch's planned structural shift onto every synced track.
/// A plan is `None` exactly when the edit preserves track length.
fn sync_ops(
    project: &Project,
    track: usize,
    batch: &Batch,
    skip: &HashSet<usize>,
) -> Result<SyncBatch, EditError> {
    let Some(plan) = batch.sync else {
        return Ok(SyncBatch::none());
    };
    let shift = plan.timeline_shift()?;
    let mut next = batch.next_clip_id;
    let zero = Seconds::from_integer(0);
    if plan.delta > zero {
        let start = plan.start;
        match shift_other_tracks(
            project, track, start, start, true, plan.delta, &mut next, skip,
        ) {
            Ok(ops) => Ok(SyncBatch::from_ops(ops, shift)),
            Err(SyncError::Skip(reason)) => Ok(SyncBatch::skipped(Some(shift), reason)),
            Err(SyncError::Fatal(e)) => Err(e),
        }
    } else {
        let TimelineShift::Remove { start, end } = shift else {
            unreachable!("a negative delta plans a removal")
        };
        match shift_other_tracks(
            project, track, start, end, false, plan.delta, &mut next, skip,
        ) {
            Ok(ops) => Ok(SyncBatch::from_ops(ops, shift)),
            Err(SyncError::Skip(reason)) => Ok(SyncBatch::skipped(Some(shift), reason)),
            Err(SyncError::Fatal(e)) => Err(e),
        }
    }
}

/// Plan the other-track ops for a base batch that the caller will add to the
/// same undo entry (the range-paste paths build their batch before applying).
/// `skip` is reported as a notice instead of an error.
pub(super) fn plan_sync(
    project: &Project,
    track: usize,
    batch: &Batch,
) -> Result<SyncBatch, EditError> {
    plan_sync_skipping(project, track, batch, &HashSet::new())
}

/// [`plan_sync`] excluding tracks a link group already edited directly.
pub(super) fn plan_sync_skipping(
    project: &Project,
    track: usize,
    batch: &Batch,
    skip: &HashSet<usize>,
) -> Result<SyncBatch, EditError> {
    if !is_base_video_track(project, track) {
        return Ok(SyncBatch::none());
    }
    sync_ops(project, track, batch, skip)
}

/// Apply a batch, extending it with the other-track shift when the target is
/// the base video track. A sync that cannot be expressed (a transition
/// boundary on another track) leaves that track local and says so; the base
/// edit still lands.
pub(super) fn apply_synced(
    project: &mut Project,
    history: &mut History,
    track: usize,
    mut batch: Batch,
    from: f64,
) -> Result<Outcome, EditError> {
    let mut shift = None;
    if is_base_video_track(project, track) {
        let plan = sync_ops(project, track, &batch, &HashSet::new())?;
        batch.ops.extend(plan.ops);
        shift = plan.shift;
        if let Some(reason) = plan.skipped {
            batch.desc.push_str(&format!(" — sync skipped: {reason}"));
        }
    }
    apply_shifted(project, history, batch, from, shift)
}
