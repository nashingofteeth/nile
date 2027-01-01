//! Applying a batch of ops and substituting one side of a recorded change.
//!
//! `History::apply` is the write path: it snapshots, applies, clamps and
//! records. The `substitute` family is the read-back path used by undo/redo:
//! each verifies the live project against the recorded side before writing
//! the other one, so a stale entry refuses instead of corrupting the project.

use crate::annotation::{Annotation, reanchor_sequence, reanchor_timeline};
use crate::project::Project;
use crate::time::{Seconds, checked_frames_to_seconds, checked_mul};
use crate::timeline::{Track, TrackKind};

use super::super::clamp::{clamp_project, clamp_sources_to_media, clamp_to_media};
use super::super::clamp_nested::{checked_sequence_end, clamp_nested_sources};
use super::super::nested::check_nested_target_bounds;
use super::super::util::video_track_index;
use super::super::{Batch, EditError, EditOp, TimelineShift};
use super::History;
use super::change::{
    AnnotationsChange, AssetChange, AudioChange, Change, MediaGroupsChange, TrackChange,
    TracksChange, has_timeline_anchors, scoped_annotations, segment_from_atom, snapshot_track,
};

impl History {
    /// Bring every recorded track snapshot for the active sequence onto the
    /// project's current frame grid and media bounds, re-anchor its recorded
    /// timeline annotations, and rescale recorded playhead frames when the
    /// grid changed.
    ///
    /// Entries from the committed stack that cannot be clamped without
    /// dropping segments are discarded (old history is re-baselined); entries
    /// already pushed in an open action batch are kept and clamped so the
    /// batch remains one undo step, and a failure to clamp one of those
    /// returns `false` for the caller to roll back the batch.
    pub(crate) fn clamp_snapshots(&mut self, project: &Project, old_fps: Option<Seconds>) -> bool {
        let fps = project.fps;
        let durations: Vec<(u32, Seconds)> = project
            .media
            .iter()
            .filter(|asset| !asset.is_image())
            .filter_map(|asset| asset.duration().map(|d| (asset.id, d)))
            .collect();
        let media = |id: u32| {
            durations
                .iter()
                .find_map(|(asset, duration)| (*asset == id).then_some(*duration))
        };
        let active = project.active_id();
        let ends: std::collections::BTreeMap<u32, Seconds> = project
            .sequences
            .iter()
            .filter_map(|sequence| Some((sequence.id, checked_sequence_end(sequence)?)))
            .collect();
        let current_tracks = project.timeline.tracks.as_slice();
        let mut spans: Vec<(u32, Seconds, Seconds)> = clip_spans(current_tracks);
        let batch_len = if self.defer_cap {
            self.batch_added.min(self.done.len())
        } else {
            0
        };
        let batch_start = self.done.len() - batch_len;

        let mut geometry_changed = old_fps != fps;
        let mut old_ok = true;
        for change in &mut self.undone {
            let mut local = Vec::new();
            if clamp_change(
                change,
                active,
                &media,
                &ends,
                fps,
                old_fps,
                &mut local,
                &mut geometry_changed,
            ) {
                spans.extend(local);
            } else {
                old_ok = false;
            }
        }
        for change in &mut self.done[..batch_start] {
            let mut local = Vec::new();
            if clamp_change(
                change,
                active,
                &media,
                &ends,
                fps,
                old_fps,
                &mut local,
                &mut geometry_changed,
            ) {
                spans.extend(local);
            } else {
                old_ok = false;
            }
        }
        let batch_start = if old_ok {
            batch_start
        } else {
            self.done.drain(0..batch_start);
            self.undone.clear();
            geometry_changed = true;
            0
        };

        let mut batch_ok = true;
        let mut kept_batch = 0usize;
        for change in &mut self.done[batch_start..] {
            let mut local = Vec::new();
            if clamp_change(
                change,
                active,
                &media,
                &ends,
                fps,
                old_fps,
                &mut local,
                &mut geometry_changed,
            ) {
                spans.extend(local);
                kept_batch += 1;
            } else {
                batch_ok = false;
            }
        }
        if !batch_ok {
            return false;
        }
        self.batch_added = kept_batch;

        // Reanchoring recorded annotations only shortens/drops anchors whose
        // clip/source vanished in every clamped timeline state. Use the union
        // of spans from current and recorded states, not only current tracks:
        // historical entries may refer to clips that later splits moved. Skip
        // it when geometry did not change, so a save never rewrites a deferred
        // batch's annotation snapshots outside an undoable edit.
        if geometry_changed {
            for change in self.done.iter_mut().chain(self.undone.iter_mut()) {
                filter_annotation_change(change, active, &spans);
            }
        }
        true
    }
}

fn clip_spans(tracks: &[Track]) -> Vec<(u32, Seconds, Seconds)> {
    let mut out = Vec::new();
    for track in tracks {
        for segment in &track.segments {
            match segment {
                crate::timeline::Segment::Clip(c) => {
                    out.push((c.id, c.asset_in, c.asset_out));
                }
                crate::timeline::Segment::Transition(t) => {
                    for side in [&t.a, &t.b] {
                        if let crate::timeline::TransitionSource::Clip {
                            owner: Some(id),
                            src_in,
                            src_out,
                            ..
                        } = side
                        {
                            out.push((*id, *src_in, *src_out));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    out
}

fn point_in_spans(
    clip: u32,
    source: Seconds,
    spans: &[(u32, Seconds, Seconds)],
    closed: bool,
) -> bool {
    spans.iter().any(|(id, start, end)| {
        *id == clip
            && source >= *start
            && if closed {
                source <= *end
            } else {
                source < *end
            }
    })
}

fn annotation_valid(annotation: &Annotation, spans: &[(u32, Seconds, Seconds)]) -> bool {
    match &annotation.anchor {
        crate::annotation::Anchor::Timeline { start, end } => {
            point_in_spans(start.clip, start.source, spans, false)
                && point_in_spans(end.clip, end.source, spans, start != end)
        }
        _ => true,
    }
}

fn annotation_valid_split(
    annotation: &Annotation,
    local: &[(u32, Seconds, Seconds)],
    global: &[(u32, Seconds, Seconds)],
    changed_ids: &std::collections::HashSet<u32>,
) -> bool {
    let check = |clip: u32, source: Seconds, closed: bool| {
        if changed_ids.contains(&clip) {
            point_in_spans(clip, source, local, closed)
        } else {
            point_in_spans(clip, source, global, closed)
        }
    };
    match &annotation.anchor {
        crate::annotation::Anchor::Timeline { start, end } => {
            check(start.clip, start.source, false) && check(end.clip, end.source, start != end)
        }
        _ => true,
    }
}

fn filter_annotations(list: &mut Vec<Annotation>, spans: &[(u32, Seconds, Seconds)]) {
    list.retain(|annotation| annotation_valid(annotation, spans));
}

fn filter_annotations_split(
    list: &mut Vec<Annotation>,
    local: &[(u32, Seconds, Seconds)],
    global: &[(u32, Seconds, Seconds)],
    changed_ids: &std::collections::HashSet<u32>,
) {
    list.retain(|annotation| annotation_valid_split(annotation, local, global, changed_ids));
}

fn spans_from_atoms(atoms: &[crate::edit::Atom]) -> Vec<(u32, Seconds, Seconds)> {
    let track = Track::with_segments(
        TrackKind::Video,
        atoms.iter().map(segment_from_atom).collect(),
    );
    clip_spans(std::slice::from_ref(&track))
}

fn filter_annotation_change(change: &mut Change, active: u32, spans: &[(u32, Seconds, Seconds)]) {
    match change {
        Change::Track(c) if c.sequence == active => {
            let before = spans_from_atoms(&c.before);
            let after = spans_from_atoms(&c.after);
            let changed_ids: std::collections::HashSet<u32> = before
                .iter()
                .chain(after.iter())
                .map(|(id, _, _)| *id)
                .collect();
            filter_annotations_split(&mut c.annotations_before, &before, spans, &changed_ids);
            filter_annotations_split(&mut c.annotations_after, &after, spans, &changed_ids);
        }
        Change::Tracks(c) if c.sequence == active => {
            let before = clip_spans(&c.before);
            let after = clip_spans(&c.after);
            filter_annotations(&mut c.annotations_before, &before);
            filter_annotations(&mut c.annotations_after, &after);
        }
        Change::Annotations(c) if c.sequence == active => {
            filter_annotations(&mut c.before, spans);
            filter_annotations(&mut c.after, spans);
        }
        // Grouped action batches defer annotation reconciliation across their
        // child changes until a later retarget repairs the final state. Their
        // child snapshots intentionally hold transient annotation lists, so a
        // save-time geometry clamp must not prune them out of the undo group.
        Change::Group(_) => {}
        _ => {}
    }
}

fn rescale_frame(frame: i64, old_fps: Option<Seconds>, new_fps: Seconds) -> i64 {
    let old_secs = match old_fps {
        Some(fps) => match checked_frames_to_seconds(frame, fps) {
            Some(secs) => secs,
            None => return frame,
        },
        None => Seconds::from_integer(frame),
    };
    match checked_mul(&old_secs, &new_fps) {
        Some(frames) => frames.round().to_integer(),
        None => frame,
    }
}

fn rescale_playhead(playhead: &mut i64, old_fps: Option<Seconds>, new_fps: Option<Seconds>) {
    if old_fps != new_fps
        && let Some(new_fps) = new_fps
    {
        *playhead = rescale_frame(*playhead, old_fps, new_fps);
    }
}

fn rescale_change(change: &mut Change, old_fps: Option<Seconds>, new_fps: Option<Seconds>) {
    match change {
        Change::Track(c) => rescale_playhead(&mut c.playhead, old_fps, new_fps),
        Change::Tracks(c) => rescale_playhead(&mut c.playhead, old_fps, new_fps),
        Change::Assets(c) => rescale_playhead(&mut c.playhead, old_fps, new_fps),
        Change::MediaGroups(c) => rescale_playhead(&mut c.playhead, old_fps, new_fps),
        Change::Annotations(c) => rescale_playhead(&mut c.playhead, old_fps, new_fps),
        Change::Audio(c) => rescale_playhead(&mut c.playhead, old_fps, new_fps),
        Change::Group(c) => {
            rescale_playhead(&mut c.playhead, old_fps, new_fps);
            for child in &mut c.changes {
                rescale_change(child, old_fps, new_fps);
            }
        }
    }
}

fn clamp_snapshot_track(
    track: &mut Track,
    media: &dyn Fn(u32) -> Option<Seconds>,
    ends: &std::collections::BTreeMap<u32, Seconds>,
    fps: Option<Seconds>,
) {
    if let Some(fps) = fps {
        clamp_to_media(track, media, fps);
    } else {
        clamp_sources_to_media(track, media);
    }
    let target_end = |id: u32| ends.get(&id).copied();
    clamp_nested_sources(track, &target_end, fps, &mut Vec::new());
}

#[allow(clippy::too_many_arguments)]
fn clamp_change(
    change: &mut Change,
    active: u32,
    media: &dyn Fn(u32) -> Option<Seconds>,
    ends: &std::collections::BTreeMap<u32, Seconds>,
    fps: Option<Seconds>,
    old_fps: Option<Seconds>,
    spans: &mut Vec<(u32, Seconds, Seconds)>,
    changed: &mut bool,
) -> bool {
    rescale_change(change, old_fps, fps);
    match change {
        Change::Track(c) if c.sequence == active => {
            let old_before = Track::with_segments(
                TrackKind::Video,
                c.before.iter().map(segment_from_atom).collect(),
            );
            let old_after = Track::with_segments(
                TrackKind::Video,
                c.after.iter().map(segment_from_atom).collect(),
            );
            let mut new_before = old_before.clone();
            let mut new_after = old_after.clone();
            clamp_snapshot_track(&mut new_before, media, ends, fps);
            clamp_snapshot_track(&mut new_after, media, ends, fps);
            if new_before.segments.len() != old_before.segments.len()
                || new_after.segments.len() != old_after.segments.len()
            {
                *changed = true;
                return false;
            }
            let before = snapshot_track(&new_before);
            let after = snapshot_track(&new_after);
            *changed |= before != c.before || after != c.after;
            c.before = before;
            c.after = after;
            spans.extend(clip_spans(std::slice::from_ref(&new_before)));
            spans.extend(clip_spans(std::slice::from_ref(&new_after)));
            true
        }
        Change::Tracks(c) if c.sequence == active => {
            let old_before = c.before.clone();
            let old_after = c.after.clone();
            let mut new_before = old_before.clone();
            let mut new_after = old_after.clone();
            for track in &mut new_before {
                clamp_snapshot_track(track, media, ends, fps);
            }
            for track in &mut new_after {
                clamp_snapshot_track(track, media, ends, fps);
            }
            let same_lengths = new_before.len() == old_before.len()
                && new_after.len() == old_after.len()
                && new_before
                    .iter()
                    .zip(&old_before)
                    .all(|(a, b)| a.segments.len() == b.segments.len())
                && new_after
                    .iter()
                    .zip(&old_after)
                    .all(|(a, b)| a.segments.len() == b.segments.len());
            if !same_lengths {
                *changed = true;
                return false;
            }
            *changed |= new_before != old_before || new_after != old_after;
            c.before = new_before.clone();
            c.after = new_after.clone();
            spans.extend(clip_spans(&new_before));
            spans.extend(clip_spans(&new_after));
            true
        }
        Change::Group(c) => {
            for child in &mut c.changes {
                let mut local = Vec::new();
                if !clamp_change(
                    child, active, media, ends, fps, old_fps, &mut local, changed,
                ) {
                    return false;
                }
                spans.extend(local);
            }
            true
        }
        _ => true,
    }
}

impl History {
    /// Apply `batch` (records `playhead` — the timeline frame the edit was
    /// made from — so undo/redo can return there). Returns `false` when the
    /// post-clamp result is identical to the pre-edit project: a dropped
    /// paste must not record a phantom transaction, bump the revision or
    /// manual-edit count, or clear the redo stack.
    pub fn apply(
        &mut self,
        project: &mut Project,
        batch: Batch,
        playhead: i64,
    ) -> Result<bool, EditError> {
        self.apply_shifted(project, batch, playhead, None)
    }

    /// [`History::apply`] with the structural timeline shift the batch makes,
    /// so sequence-level markers follow the inserted/removed span in action
    /// order (including deferred action batches, where each child shifts now
    /// and records the before/after annotation lists for undo).
    pub fn apply_shifted(
        &mut self,
        project: &mut Project,
        batch: Batch,
        playhead: i64,
        shift: Option<TimelineShift>,
    ) -> Result<bool, EditError> {
        if batch.ops.is_empty() {
            validate_history(project, project.active_id(), self.defer_annotations)?;
            return Ok(false);
        }
        // A sync ripple edits several tracks at once. Snapshot the whole track
        // list (the same shape as track add/mute/rm), so one undo restores
        // every shifted track together.
        let sequence = project.active_id();
        let before_annotations = scoped_annotations(project, sequence);
        let touched = batch_tracks(&batch);
        if touched.len() > 1 {
            return self.apply_multi_track(
                project,
                batch,
                playhead,
                sequence,
                before_annotations,
                shift,
            );
        }
        let track = batch_track(&batch, project)?;
        // The whole track list is needed to (a) reanchor timeline annotations
        // and (b) notice a clamp repair on a track the batch did not touch.
        // Capturing it before the edit keeps that repair inside the recorded
        // change; a one-track project (no other track can be repaired) keeps
        // the cheap path without the clone.
        let needs_tracks =
            project.timeline.tracks.len() > 1 || has_timeline_anchors(&before_annotations);
        let before_tracks = needs_tracks.then(|| project.timeline.tracks.clone());
        let saved_track = project.timeline.tracks[track].clone();
        let before = snapshot_track(&saved_track);
        // Clamp before snapshotting: the recorded `after` must be the state
        // undo restores, so a batch can never leave a clip reading past EOF
        // or a sub-frame sliver behind.
        if let Err(e) = apply_batch(project, &batch.ops) {
            project.timeline.tracks[track] = saved_track;
            return Err(e);
        }
        let notes = clamp_project(project);
        // `clamp_project` runs on every track, so it can repair a neighbour
        // the batch never touched and the master sync flag on the edited
        // track itself. Those writes are outside a `TrackChange`; if either
        // happened, record the whole track list so one undo restores every
        // track's pre-edit state.
        let repaired_neighbour = before_tracks.as_ref().is_some_and(|before| {
            before.iter().enumerate().any(|(i, prior)| {
                i != track
                    && project
                        .timeline
                        .tracks
                        .get(i)
                        .map(|live| live != prior)
                        .unwrap_or(true)
            })
        });
        let live_track = &project.timeline.tracks[track];
        let repaired_metadata = live_track.kind != saved_track.kind
            || live_track.muted != saved_track.muted
            || live_track.sync != saved_track.sync;
        let defer = self.defer_annotations;
        let (annotations_after, dropped) = annotations_after_edit(
            &before_annotations,
            before_tracks.as_deref(),
            &project.timeline.tracks,
            shift,
            defer,
        );
        project.replace_annotations(sequence, annotations_after.clone());
        if let Err(e) = validate_history(project, sequence, defer) {
            match &before_tracks {
                Some(tracks) => project.timeline.tracks = tracks.clone(),
                None => project.timeline.tracks[track] = saved_track.clone(),
            }
            project.replace_annotations(sequence, before_annotations);
            return Err(e);
        }
        self.warnings.extend(notes);
        self.warnings.extend(dropped);
        // A clamp that drops the batch's only clip leaves the track exactly as
        // it was: report no change and record nothing (the drop warning still
        // reaches the caller through `warnings`).
        let changed = match &before_tracks {
            Some(tracks) => {
                project.timeline.tracks != *tracks || annotations_after != before_annotations
            }
            None => {
                project.timeline.tracks[track].segments != saved_track.segments
                    || repaired_metadata
                    || annotations_after != before_annotations
            }
        };
        if !changed {
            return Ok(false);
        }
        if repaired_neighbour || repaired_metadata {
            let before = before_tracks.unwrap_or_else(|| vec![saved_track]);
            self.push_change(
                project,
                Change::Tracks(TracksChange {
                    sequence,
                    before,
                    after: project.timeline.tracks.clone(),
                    annotations_before: before_annotations,
                    annotations_after,
                    desc: batch.desc,
                    playhead,
                    provenance: self.provenance(),
                }),
            );
        } else {
            let after = snapshot_track(&project.timeline.tracks[track]);
            self.push_change(
                project,
                Change::Track(TrackChange {
                    sequence,
                    track,
                    before,
                    after,
                    annotations_before: before_annotations,
                    annotations_after,
                    desc: batch.desc,
                    playhead,
                    provenance: self.provenance(),
                }),
            );
        }
        debug_check_invariants(project);
        project.bump_revision();
        Ok(true)
    }

    /// The multi-track branch of [`History::apply`]: a sync ripple edits
    /// several tracks at once, so snapshot the whole track list (the same
    /// shape as track add/mute/rm) and record one [`Change::Tracks`] that
    /// restores every shifted track together.
    fn apply_multi_track(
        &mut self,
        project: &mut Project,
        batch: Batch,
        playhead: i64,
        sequence: u32,
        before_annotations: Vec<Annotation>,
        shift: Option<TimelineShift>,
    ) -> Result<bool, EditError> {
        let before = project.timeline.tracks.clone();
        if let Err(e) = apply_batch(project, &batch.ops) {
            project.timeline.tracks = before;
            return Err(e);
        }
        let notes = clamp_project(project);
        let defer = self.defer_annotations;
        let (annotations_after, dropped) = annotations_after_edit(
            &before_annotations,
            Some(&before),
            &project.timeline.tracks,
            shift,
            defer,
        );
        project.replace_annotations(sequence, annotations_after.clone());
        if let Err(e) = validate_history(project, sequence, defer) {
            project.timeline.tracks = before;
            project.replace_annotations(sequence, before_annotations);
            return Err(e);
        }
        self.warnings.extend(notes);
        self.warnings.extend(dropped);
        let changed = project.timeline.tracks != before || annotations_after != before_annotations;
        if !changed {
            return Ok(false);
        }
        self.push_change(
            project,
            Change::Tracks(TracksChange {
                sequence,
                before,
                after: project.timeline.tracks.clone(),
                annotations_before: before_annotations,
                annotations_after,
                desc: batch.desc,
                playhead,
                provenance: self.provenance(),
            }),
        );
        debug_check_invariants(project);
        project.bump_revision();
        Ok(true)
    }
}

fn validate_history(project: &Project, sequence: u32, defer: bool) -> Result<(), EditError> {
    check_nested_target_bounds(project, sequence)?;
    let result = if defer {
        project.validate_without_annotations()
    } else {
        project.validate()
    };
    result.map_err(EditError::from)
}

/// Re-anchor timeline annotations and shift sequence markers after an edit.
/// Deferred action batches keep timeline anchors fixed for the final
/// validation but still move sequence markers in action order.
fn annotations_after_edit(
    before: &[Annotation],
    before_tracks: Option<&[Track]>,
    after_tracks: &[Track],
    shift: Option<TimelineShift>,
    defer: bool,
) -> (Vec<Annotation>, Vec<String>) {
    let (mut after, mut warnings) = match (defer, before_tracks) {
        (true, _) | (false, None) => (before.to_vec(), Vec::new()),
        (false, Some(tracks)) => reanchor_timeline(before, tracks, after_tracks),
    };
    if let Some(shift) = shift {
        let (shifted, shift_warnings) = reanchor_sequence(&after, shift);
        after = shifted;
        warnings.extend(shift_warnings);
    }
    (after, warnings)
}

/// The distinct tracks a batch touches, in first-seen order.
fn batch_tracks(batch: &Batch) -> Vec<usize> {
    let mut tracks = Vec::new();
    for op in &batch.ops {
        let track = match op {
            EditOp::Insert { track, .. }
            | EditOp::Remove { track, .. }
            | EditOp::Replace { track, .. } => *track,
        };
        if !tracks.contains(&track) {
            tracks.push(track);
        }
    }
    tracks
}

/// Which track a single-track batch touches.
fn batch_track(batch: &Batch, project: &Project) -> Result<usize, EditError> {
    let track = match batch.ops.first() {
        Some(EditOp::Insert { track, .. })
        | Some(EditOp::Remove { track, .. })
        | Some(EditOp::Replace { track, .. }) => *track,
        None => return video_track_index(project),
    };
    if track >= project.timeline.tracks.len() {
        return Err(EditError::TrackNotFound(track));
    }
    Ok(track)
}

/// Verify the live project still matches one side of `change` and substitute
/// the other. `forward == false` is undo (expect `after`, write `before`);
/// `true` is redo. Revalidates afterwards so a stale/foreign entry refuses
/// rather than corrupting the project.
pub(super) fn substitute(
    project: &mut Project,
    change: &Change,
    forward: bool,
) -> Result<(), EditError> {
    substitute_inner(project, change, forward)?;
    project.validate().map_err(EditError::from)
}

/// Substitute one change without the trailing validation. A group runs every
/// child through this and validates once at the end, so a transient state
/// between children (for example undoing a retarget before the timeline
/// change that made it necessary) is never rejected mid-group.
fn substitute_inner(
    project: &mut Project,
    change: &Change,
    forward: bool,
) -> Result<(), EditError> {
    if let Some(sequence) = change.sequence()
        && sequence != project.active_id()
    {
        return Err(EditError::History(format!(
            "change belongs to sequence #{sequence}, active sequence is #{}",
            project.active_id()
        )));
    }
    match change {
        Change::Track(c) => substitute_topology(project, c, forward)?,
        Change::Tracks(c) => substitute_tracks(project, c, forward)?,
        Change::Assets(c) => substitute_assets(project, c, forward)?,
        Change::MediaGroups(c) => substitute_groups(project, c, forward)?,
        Change::Annotations(c) => substitute_annotations(project, c, forward)?,
        Change::Audio(c) => substitute_audio(project, c, forward)?,
        Change::Group(c) => {
            if forward {
                for change in &c.changes {
                    substitute_inner(project, change, true)?;
                }
            } else {
                for change in c.changes.iter().rev() {
                    substitute_inner(project, change, false)?;
                }
            }
        }
    }
    Ok(())
}

fn substitute_tracks(
    project: &mut Project,
    change: &TracksChange,
    forward: bool,
) -> Result<(), EditError> {
    let (expected, write) = if forward {
        (&change.before, &change.after)
    } else {
        (&change.after, &change.before)
    };
    let (expected_annotations, write_annotations) = if forward {
        (&change.annotations_before, &change.annotations_after)
    } else {
        (&change.annotations_after, &change.annotations_before)
    };
    let live_annotations: Vec<Annotation> =
        project.annotations_for(change.sequence).cloned().collect();
    if project.timeline.tracks != *expected || live_annotations != *expected_annotations {
        return Err(EditError::History(
            "track list changed outside the undo stack".to_string(),
        ));
    }
    project.timeline.tracks = write.clone();
    project.replace_annotations(change.sequence, write_annotations.clone());
    Ok(())
}

/// Verify the live track matches one side of `change` (by exact `Atom`
/// snapshot) and substitute the other.
fn substitute_topology(
    project: &mut Project,
    change: &TrackChange,
    forward: bool,
) -> Result<(), EditError> {
    let (expected, write) = if forward {
        (&change.before, &change.after)
    } else {
        (&change.after, &change.before)
    };
    let (expected_annotations, write_annotations) = if forward {
        (&change.annotations_before, &change.annotations_after)
    } else {
        (&change.annotations_after, &change.annotations_before)
    };
    let live_annotations: Vec<Annotation> =
        project.annotations_for(change.sequence).cloned().collect();
    let track = project
        .timeline
        .tracks
        .get_mut(change.track)
        .ok_or(EditError::TrackNotFound(change.track))?;
    let live = snapshot_track(track);
    if live != *expected || live_annotations != *expected_annotations {
        return Err(EditError::History(
            "timeline changed outside the undo stack".to_string(),
        ));
    }
    track.segments = write.iter().map(segment_from_atom).collect();
    project.replace_annotations(change.sequence, write_annotations.clone());
    Ok(())
}

/// Verify the live sequence's audio settings match one side of `change`
/// (exact equality) and substitute the other.
fn substitute_audio(
    project: &mut Project,
    change: &AudioChange,
    forward: bool,
) -> Result<(), EditError> {
    let (expected, write) = if forward {
        (&change.before, &change.after)
    } else {
        (&change.after, &change.before)
    };
    let sequence = project
        .sequence_mut(change.sequence)
        .ok_or_else(|| EditError::History(format!("sequence #{} is missing", change.sequence)))?;
    if sequence.audio != *expected {
        return Err(EditError::History(
            "sequence audio changed outside the undo stack".to_string(),
        ));
    }
    sequence.audio = *write;
    Ok(())
}

/// Verify the live group list matches one side of `change` (exact equality)
/// and substitute the other.
fn substitute_groups(
    project: &mut Project,
    change: &MediaGroupsChange,
    forward: bool,
) -> Result<(), EditError> {
    let (expected, write) = if forward {
        (&change.before, &change.after)
    } else {
        (&change.after, &change.before)
    };
    if project.groups != *expected {
        return Err(EditError::History(
            "media groups changed outside the undo stack".to_string(),
        ));
    }
    project.groups = write.clone();
    Ok(())
}

/// Verify the live annotations for `change.sequence` match one side of the
/// change, then substitute only that sequence's list.
fn substitute_annotations(
    project: &mut Project,
    change: &AnnotationsChange,
    forward: bool,
) -> Result<(), EditError> {
    let (expected, write) = if forward {
        (&change.before, &change.after)
    } else {
        (&change.after, &change.before)
    };
    let live: Vec<Annotation> = project.annotations_for(change.sequence).cloned().collect();
    if live != *expected {
        return Err(EditError::History(
            "annotations changed outside the undo stack".to_string(),
        ));
    }
    project.replace_annotations(change.sequence, write.clone());
    Ok(())
}

/// Verify the live media pool matches one side of `change` (exact equality,
/// including probes) and substitute the other.
fn substitute_assets(
    project: &mut Project,
    change: &AssetChange,
    forward: bool,
) -> Result<(), EditError> {
    let (expected, write) = if forward {
        (&change.before, &change.after)
    } else {
        (&change.after, &change.before)
    };
    if project.media != *expected {
        return Err(EditError::History(
            "media pool changed outside the undo stack".to_string(),
        ));
    }
    project.media = write.clone();
    Ok(())
}

/// Apply ops in order; on any failure, roll back the applied prefix in
/// reverse so the project is exactly as it was before.
fn debug_check_invariants(project: &Project) {
    debug_assert!(
        project.invariants_for_edit().is_ok(),
        "model invariants after apply: {:?}",
        project.invariants_for_edit()
    );
}

fn apply_batch(project: &mut Project, ops: &[EditOp]) -> Result<(), EditError> {
    for (applied, op) in ops.iter().enumerate() {
        if let Err(e) = op.apply(project) {
            for prev in ops[..applied].iter().rev() {
                // Inverses of applied ops must succeed; if they don't,
                // that's a bug we want to see loudly, not silently corrupt.
                prev.invert().apply(project).expect("history rollback");
            }
            return Err(e);
        }
    }
    Ok(())
}
