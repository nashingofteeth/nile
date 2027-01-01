//! Small pure helpers shared by the edit operations: track lookup, frame
//! snapping, segment search and gap/merge plumbing. Everything here is
//! `pub(super)`: the operations are the public surface, these are not.

use std::collections::HashSet;

use crate::project::Project;
use crate::time::{
    Seconds, checked_add, checked_frames_to_seconds, checked_sub, format_seconds,
    product_at_least_one,
};
use crate::timeline::{
    Clip, Gap, MAX_TIMELINE_SECONDS, Segment, TimelineError, Track, TrackKind,
    checked_source_span as checked_span_of,
};

use super::{Batch, EditError, EditOp};

pub(super) fn video_track_index(project: &Project) -> Result<usize, EditError> {
    project
        .timeline
        .tracks
        .iter()
        .position(|t| t.kind == TrackKind::Video)
        .ok_or(EditError::Timeline(TimelineError::NoVideoTrack))
}

/// The track at `ti`, or `TrackNotFound` — `*_on` ops take a caller-supplied
/// index, so a stale/out-of-range one must error, not panic.
pub(super) fn track_at(project: &Project, ti: usize) -> Result<&Track, EditError> {
    project
        .timeline
        .tracks
        .get(ti)
        .ok_or(EditError::TrackNotFound(ti))
}

/// Snap a float playhead to the nearest frame of the project's fps.
/// Without a known fps (empty project), whole seconds are the grid.
/// Snap a position to the frame grid. Positions beyond the timeline limit
/// are refused *here* — before any duration arithmetic can overflow (a
/// `--at 1e18` used to saturate to `i64::MAX` frames and wrap the track's
/// length negative).
pub(crate) fn snap(project: &Project, t: f64) -> Result<Seconds, EditError> {
    let limit = MAX_TIMELINE_SECONDS as f64;
    if !t.is_finite() || t.abs() > limit {
        return Err(EditError::TooLong(MAX_TIMELINE_SECONDS));
    }
    match project.fps {
        Some(fps) => {
            let n = (t * secs_f64(&fps)).round() as i64;
            checked_frames_to_seconds(n, fps).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))
        }
        None => Ok(Seconds::from_integer(t.round() as i64)),
    }
}

/// A user-supplied position as an exact rational, without snapping it to the
/// frame grid. `--at` arrives as `f64`; rounding it *before* looking up the
/// segment can move it across a cut (`1.99` snaps to the next clip's start at
/// 30 fps), so target resolution keeps the raw position.
pub(crate) fn exact_time(at: f64) -> Result<Seconds, EditError> {
    let limit = MAX_TIMELINE_SECONDS as f64;
    if !at.is_finite() || at.abs() > limit {
        return Err(EditError::TooLong(MAX_TIMELINE_SECONDS));
    }
    Seconds::approximate_float(at).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))
}

/// The segment containing an *unsnapped* position. `out` is the edge-trim
/// convention: an exact cut belongs to the segment starting there for an out
/// edge (`o`) and the one ending there for an in edge (`i`); every other
/// position uses the half-open `[start, end)` span (the same rule as delete).
pub(crate) fn raw_index_at(track: &Track, at: f64, out: bool) -> Result<Option<usize>, EditError> {
    let t = exact_time(at)?;
    let mut acc = Seconds::from_integer(0);
    for (i, segment) in track.segments.iter().enumerate() {
        let end = acc + segment.duration();
        if t == acc {
            return Ok(if out { Some(i) } else { i.checked_sub(1) });
        }
        if acc < t && t < end {
            return Ok(Some(i));
        }
        if t == end {
            return Ok(if out {
                (i + 1 < track.segments.len()).then_some(i + 1)
            } else {
                Some(i)
            });
        }
        acc = end;
    }
    Ok(None)
}

pub(super) fn secs_f64(t: &Seconds) -> f64 {
    *t.numer() as f64 / *t.denom() as f64
}

/// Frame label for user-facing notices (`f19`) so messages read in frames
/// rather than long decimals. 0-based (frame 0 is the first frame),
/// matching the timecode and history. Without a frame rate it falls back
/// to seconds. (Not for ffmpeg arguments — those stay numeric seconds.)
pub(super) fn stamp(project: &Project, t: &Seconds) -> String {
    match project.fps.as_ref() {
        Some(fps) => format!("f{}", (secs_f64(t) * secs_f64(fps)).round() as i64),
        None => format_seconds(t),
    }
}

/// Result of a trim must leave at least one frame.
/// Every duration-changing op refuses a span that can't be represented on
/// the frame grid: a *sub-frame* span (0.9 frames is not one frame —
/// rounding it up to pass was a bug that let `speed` leave a 0.03 s clip
/// in a 30 fps timeline).
pub(super) fn at_least_a_frame(project: &Project, dur: &Seconds) -> Result<(), EditError> {
    let fps = project.fps.ok_or(EditError::NoFps)?;
    // Compare `dur * fps >= 1` exactly instead of multiplying first: the
    // product's denominator overflows `i64` for a tiny positive fps.
    if product_at_least_one(dur, &fps) {
        Ok(())
    } else {
        Err(EditError::TooShort)
    }
}

/// Whether a split at timeline offset `off` inside a clip of `dur` leaves a
/// usable head and tail. A piece under one frame counts as "at that edge",
/// so a split can never strand a sub-frame sliver (which would then round to
/// a zero-frame history atom).
pub(super) fn split_sides(project: &Project, dur: Seconds, off: Seconds) -> (bool, bool) {
    let usable = |d: Seconds| d > Seconds::from_integer(0) && at_least_a_frame(project, &d).is_ok();
    (usable(off), usable(dur - off))
}

/// The contiguous gap REGION containing the (snapped) playhead —
/// adjacent gaps read as one region. Returns
/// (track, first index, last index, region start, region end).
pub(super) fn gap_region_at(
    project: &Project,
    track: usize,
    t: &Seconds,
) -> Result<(usize, usize, usize, Seconds, Seconds), EditError> {
    let ti = track;
    let track = project
        .timeline
        .tracks
        .get(ti)
        .ok_or(EditError::TrackNotFound(ti))?;
    let si = track.index_at(*t).ok_or(EditError::NoSegment)?;
    if !matches!(track.segments[si], Segment::Gap(_)) {
        return Err(EditError::NoGap); // inside a clip
    }
    let mut first = si;
    while first > 0 && matches!(track.segments[first - 1], Segment::Gap(_)) {
        first -= 1;
    }
    let mut last = si;
    while last + 1 < track.segments.len() && matches!(track.segments[last + 1], Segment::Gap(_)) {
        last += 1;
    }
    let start = track.start_of(first);
    let end = checked_time_add(&track.start_of(last), &track.segments[last].duration())?;
    Ok((ti, first, last, start, end))
}

/// A timeline-space span expressed in a clip's source space
/// (`source = timeline × speed`). Edits are made in timeline time; a clip's
/// `asset_in/out` are source time, so every delta crossing that boundary
/// scales by the clip's speed — the delta form of `source_time`, which
/// [`Clip::source_at`] uses for an absolute source position. Checked: a hostile
/// rate times the span can overflow the exact rational, so callers refuse
/// with `TooLong` instead of letting `Ratio` panic in debug (or wrap in
/// release).
pub(super) fn checked_source_span(c: &Clip, timeline: Seconds) -> Option<Seconds> {
    checked_span_of(timeline, c.speed)
}

/// A clip edge crossed from `base` by `timeline × speed`, checked on both the
/// product and the addition/subtraction. Returns the bound and the scaled
/// span (for the caller's error detail).
pub(super) fn checked_source_edge(
    c: &Clip,
    timeline: Seconds,
    base: &Seconds,
    extend: bool,
) -> Result<(Seconds, Seconds), EditError> {
    let span = checked_source_span(c, timeline).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let edge = if extend {
        checked_add(base, &span)
    } else {
        checked_sub(base, &span)
    }
    .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    Ok((edge, span))
}

/// Timeline rational addition/subtraction with the shared `TooLong` refusal,
/// so a hostile playhead/segment denominator pair cannot panic inside `Ratio`.
pub(super) fn checked_time_add(a: &Seconds, b: &Seconds) -> Result<Seconds, EditError> {
    checked_add(a, b).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))
}

/// [`checked_time_add`] for timeline subtraction.
pub(super) fn checked_time_sub(a: &Seconds, b: &Seconds) -> Result<Seconds, EditError> {
    checked_sub(a, b).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))
}

/// Merge two newly-adjacent segments into a seamless whole, if they
/// form one: gaps always merge; clips merge iff same asset + contiguous
/// source (prev.asset_out == next.asset_in, exact) and the same speed. The
/// merged clip keeps the earlier segment's id (mirrors split, which keeps
/// the original id on the left half).
pub(super) fn merge_pair(left: &Segment, right: &Segment) -> Option<Segment> {
    match (left, right) {
        (Segment::Gap(a), Segment::Gap(b)) => Some(Segment::Gap(Gap {
            duration: a.duration + b.duration,
        })),
        (Segment::Clip(a), Segment::Clip(b))
            if a.asset == b.asset
                && a.asset_out == b.asset_in
                && a.speed == b.speed
                && a.effects == b.effects
                && a.link == b.link =>
        {
            Some(Segment::Clip(Clip {
                id: a.id,
                asset: a.asset,
                asset_in: a.asset_in,
                asset_out: b.asset_out,
                speed: a.speed,
                effects: a.effects.clone(),
                link: a.link,
            }))
        }
        _ => None,
    }
}

/// Human note for a merge, appended to the batch description.
pub(super) fn merge_note(left: &Segment, right: &Segment) -> String {
    match (left, right) {
        (Segment::Clip(a), Segment::Clip(b)) => format!("merged clips #{}+#{}", a.id, b.id),
        _ => "merged gaps".to_string(),
    }
}

/// Fold any adjacent Gap segments a batch produced and keep the "never two
/// adjacent gaps" invariant at the batch boundary. Ops are simulated on a
/// clone so callers do not have to reason about index shifts from removals;
/// a clean result returns the original `batch` unchanged.
pub(super) fn coalesce_gaps_in_batch(
    project: &Project,
    track: usize,
    batch: Batch,
) -> Result<Batch, EditError> {
    let before = project
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?
        .segments
        .clone();
    let mut after = project.clone();
    for op in &batch.ops {
        op.apply(&mut after)?;
    }
    let segments = &mut after
        .timeline
        .track_mut(track)
        .ok_or(EditError::TrackNotFound(track))?
        .segments;
    let mut merged: Vec<Segment> = Vec::with_capacity(segments.len());
    for segment in segments.drain(..) {
        if let (Some(Segment::Gap(previous)), Segment::Gap(next)) = (merged.last_mut(), &segment) {
            previous.duration = checked_add(&previous.duration, &next.duration)
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
        } else {
            merged.push(segment);
        }
    }
    if merged.len() == before.len() {
        return Ok(batch);
    }
    let desc = batch.desc.clone();
    Ok(super::clip::replace_track_batch(
        track, &before, merged, desc,
    ))
}

/// Build a Replace+Inserts batch that swaps the segment at `index` for a
/// list of pieces (splits and inserts). The first piece rides the
/// Replace, the rest are Inserted after it.
pub(super) fn replace_with_many(
    track_idx: usize,
    index: usize,
    before: &Segment,
    pieces: Vec<Segment>,
) -> Vec<EditOp> {
    let mut ops = Vec::new();
    ops.push(EditOp::Replace {
        track: track_idx,
        index,
        before: before.clone(),
        after: pieces[0].clone(),
    });
    for (k, piece) in pieces[1..].iter().enumerate() {
        ops.push(EditOp::Insert {
            track: track_idx,
            index: index + 1 + k,
            segment: piece.clone(),
        });
    }
    ops
}

/// A gap piece, omitted when its duration rounds to nothing.
pub(super) fn gap_piece(duration: Seconds) -> Option<Segment> {
    if duration > Seconds::from_integer(0) {
        Some(Segment::Gap(Gap { duration }))
    } else {
        None
    }
}

/// Describe an absorbed segment for the batch description.
pub(super) fn segment_note(seg: &Segment) -> String {
    match seg {
        Segment::Gap(_) => "gap".to_string(),
        Segment::Clip(c) => format!("clip #{}", c.id),
        Segment::Transition(t) => format!("transition #{}", t.id),
        Segment::Text(t) => format!("text #{}", t.id),
        Segment::Adjustment(a) => format!("adjustment #{}", a.id),
        Segment::Sequence(n) => format!("nested sequence #{}", n.id),
    }
}

/// Segment-id allocator shared by paste/insert/replace payloads.
///
/// By default every id carrying payload allocates a fresh id (the historical
/// register/paste rule). `with_explicit_ids` opts a wire payload into keeping
/// a nonzero id when it is unused in the active sequence (all tracks), unique
/// within the payload, and not the reserved `u32::MAX`; `0` still asks for a
/// fresh id. Explicit ids advance the cursor past themselves so a later
/// auto-assigned segment in the same payload cannot collide.
pub(super) struct IdCursor<'a> {
    project: &'a Project,
    used: HashSet<u32>,
    cursor: Option<Option<u32>>,
    respect_explicit: bool,
}

impl<'a> IdCursor<'a> {
    pub(super) fn new(project: &'a Project) -> Self {
        let mut used = HashSet::new();
        for segment in project
            .timeline
            .tracks
            .iter()
            .flat_map(|track| &track.segments)
        {
            match segment {
                Segment::Clip(c) => {
                    used.insert(c.id);
                }
                Segment::Text(t) => {
                    used.insert(t.id);
                }
                Segment::Adjustment(a) => {
                    used.insert(a.id);
                }
                Segment::Sequence(n) => {
                    used.insert(n.id);
                }
                Segment::Transition(t) => {
                    used.insert(t.id);
                    if let Some(owner) = t.a.owner() {
                        used.insert(owner);
                    }
                    if let Some(owner) = t.b.owner() {
                        used.insert(owner);
                    }
                }
                Segment::Gap(_) => {}
            }
        }
        Self {
            project,
            used,
            cursor: None,
            respect_explicit: false,
        }
    }

    pub(super) fn with_explicit_ids(project: &'a Project) -> Self {
        Self {
            respect_explicit: true,
            ..Self::new(project)
        }
    }

    fn seed(&mut self) -> Result<(), EditError> {
        if self.cursor.is_none() {
            self.cursor = Some(Some(self.project.next_clip_id()?));
        }
        Ok(())
    }

    /// Allocate the next fresh id, skipping any explicitly claimed id.
    pub(super) fn take(&mut self) -> Result<u32, EditError> {
        self.seed()?;
        loop {
            let cursor = self.cursor.as_mut().expect("the cursor was just seeded");
            let id = Project::take_clip_id(cursor)?;
            if self.used.insert(id) {
                return Ok(id);
            }
        }
    }

    /// Resolve an explicit payload id (`0` allocates a fresh one). Without
    /// `with_explicit_ids` every payload id allocates fresh.
    pub(super) fn take_or_explicit(&mut self, requested: u32) -> Result<u32, EditError> {
        if !self.respect_explicit || requested == 0 {
            return self.take();
        }
        if requested == u32::MAX {
            return Err(EditError::InvalidSegment(format!(
                "segment id {requested} is reserved"
            )));
        }
        if !self.used.insert(requested) {
            return Err(crate::project::ProjectError::SegmentDuplicate(
                self.project.active_id(),
                requested,
            )
            .into());
        }
        if self.cursor.is_none() {
            self.cursor = self.project.next_clip_id().ok().map(Some);
        }
        if let Some(Some(cursor)) = self.cursor
            && cursor <= requested
        {
            self.cursor = Some(requested.checked_add(1).filter(|id| *id != u32::MAX));
        }
        Ok(requested)
    }
}
