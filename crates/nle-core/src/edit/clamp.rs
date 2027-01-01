//! Keeping the model inside its media: every write path that can move a
//! source in/out calls `clamp_to_media`, and `purge_stumps` drops the
//! sub-frame leftovers a grid-snapped edit can strand.

use std::collections::BTreeMap;

use crate::project::Project;
use crate::time::{
    Seconds, checked_add, checked_frames_to_seconds, checked_sub, format_seconds, whole_frames,
};
use crate::timeline::{
    Clip, Gap, Segment, Track, Transition, TransitionSource, checked_offset_of_source,
    checked_source_span, checked_source_time, source_time,
};

use super::clamp_nested::{
    checked_sequence_end, clamp_active_nested, clamp_nested_duration, clamp_nested_sources,
    nested_postorder, sequence_ends,
};

/// Snap one clip's media-clamped out-point onto the frame grid, keeping the
/// source boundaries inside the media. Returns the frame count used for the
/// whole-frame check (or `None` when the grid cannot represent the span) and
/// the chosen out-point. A checked failure at an extreme rate falls back to
/// the media-clamped out-point instead of panicking.
fn clamp_clip_out(
    in_: Seconds,
    speed: Seconds,
    out: Seconds,
    media_end: Seconds,
    fps: Seconds,
) -> (Option<i64>, Seconds) {
    let frame_secs = |n: i64| checked_frames_to_seconds(n, fps);
    let mut frames =
        checked_offset_of_source(in_, speed, out).and_then(|span| whole_frames(span, fps));
    let new_out = match frames {
        Some(n) => match frame_secs(n) {
            Some(step) => match checked_source_time(in_, speed, step) {
                Some(new_out) if new_out <= media_end => new_out,
                Some(_) => {
                    frames = Some(n - 1);
                    frame_secs(n - 1)
                        .and_then(|step| checked_source_time(in_, speed, step))
                        .unwrap_or(out)
                }
                None => {
                    frames = None;
                    out
                }
            },
            None => out,
        },
        None => out,
    };
    (frames, new_out)
}

/// What clamping one transition side did.
enum SideClamp {
    Kept,
    Clamped,
    Outside,
}

/// Clamp one transition side to its asset while preserving its playback rate
/// across a duration snap. `keep_out` anchors an outgoing (left) side at its
/// outer out-point and an incoming (right) side at its in-point. A side with
/// unknown media duration is left untouched, like the clip clamp.
fn clamp_transition_side(
    side: &mut TransitionSource,
    old_dur: Seconds,
    new_dur: Seconds,
    media: &dyn Fn(u32) -> Option<Seconds>,
    keep_out: bool,
) -> SideClamp {
    let TransitionSource::Clip { asset, .. } = side else {
        return SideClamp::Kept;
    };
    let Some(d) = media(*asset) else {
        return SideClamp::Kept;
    };
    let zero = Seconds::from_integer(0);
    let (old_in, old_out) = match side {
        TransitionSource::Clip {
            src_in, src_out, ..
        } => (*src_in, *src_out),
        TransitionSource::Black => unreachable!("matched a clip side above"),
    };
    // A side already wholly past the media has no overlap to preserve; the
    // transition is dropped rather than resurrected inside the file.
    if old_out.min(d) <= old_in.max(zero) {
        return SideClamp::Outside;
    }
    let span = checked_sub(&old_out, &old_in).unwrap_or(zero);
    let target_span = side
        .checked_rate(old_dur)
        .and_then(|rate| checked_source_span(new_dur, rate))
        .unwrap_or(span);
    // The media length caps the span when the side was already out of bounds.
    let target_span = if target_span > d { d } else { target_span };
    let (new_in, new_out) = if keep_out {
        let out = old_out.min(d).max(zero);
        let mut in_ = checked_sub(&out, &target_span).unwrap_or(zero);
        if in_ < zero {
            in_ = zero;
            let out = checked_add(&in_, &target_span).unwrap_or(d).min(d);
            (in_, out)
        } else {
            (in_, out)
        }
    } else {
        let in_ = old_in.max(zero).min(d);
        let mut out = checked_add(&in_, &target_span).unwrap_or(d);
        if out > d {
            out = d;
            let in_ = checked_sub(&out, &target_span).unwrap_or(zero).max(zero);
            (in_, out)
        } else {
            (in_, out)
        }
    };
    if new_out <= new_in {
        return SideClamp::Outside;
    }
    let clamped = new_in != old_in || new_out != old_out;
    let TransitionSource::Clip {
        src_in, src_out, ..
    } = side
    else {
        unreachable!("matched a clip side above")
    };
    *src_in = new_in;
    *src_out = new_out;
    if clamped {
        SideClamp::Clamped
    } else {
        SideClamp::Kept
    }
}

/// Coalesce adjacent gaps left behind when a clamp dropped a segment between
/// them.
pub(super) fn fold_adjacent_gaps(track: &mut Track) {
    let mut out: Vec<Segment> = Vec::with_capacity(track.segments.len());
    for segment in track.segments.drain(..) {
        if let (Segment::Gap(gap), Some(Segment::Gap(prev))) = (&segment, out.last_mut()) {
            prev.duration += gap.duration;
        } else {
            out.push(segment);
        }
    }
    track.segments = out;
}

/// Find the nearest clip before/after `from`, skipping gaps like the
/// transition invariant does. Returns `(index, asset, asset_in, asset_out)`.
fn neighbour_clip(
    segments: &[Segment],
    from: usize,
    before: bool,
) -> Option<(usize, u32, Seconds, Seconds)> {
    let visit = |j: usize| match &segments[j] {
        Segment::Gap(_) => None,
        Segment::Clip(c) => Some((j, c.asset, c.asset_in, c.asset_out)),
        _ => Some((
            usize::MAX,
            0,
            Seconds::from_integer(0),
            Seconds::from_integer(0),
        )),
    };
    if before {
        for j in (0..from).rev() {
            match visit(j) {
                None => continue,
                Some((usize::MAX, ..)) => return None,
                Some(found) => return Some(found),
            }
        }
    } else {
        for j in from + 1..segments.len() {
            match visit(j) {
                None => continue,
                Some((usize::MAX, ..)) => return None,
                Some(found) => return Some(found),
            }
        }
    }
    None
}

fn current_clip(
    segments: &[Segment],
    drop: &[bool],
    old: Option<(usize, u32, Seconds, Seconds)>,
) -> Option<(u32, Seconds, Seconds)> {
    let (j, _, _, _) = old?;
    if drop[j] {
        return None;
    }
    match &segments[j] {
        Segment::Clip(c) => Some((c.asset, c.asset_out, c.asset_in)),
        _ => None,
    }
}

/// Align one transition clip side to its clamped neighbour. Returns true when
/// the transition must be dropped.
#[allow(clippy::too_many_arguments)]
fn align_side(
    id: u32,
    outgoing: bool,
    side: &mut TransitionSource,
    old_side: &TransitionSource,
    old_clip: Option<(usize, u32, Seconds, Seconds)>,
    current: Option<(u32, Seconds, Seconds)>,
    drop: &[bool],
    media: &dyn Fn(u32) -> Option<Seconds>,
    notes: &mut Vec<String>,
) -> bool {
    let zero = Seconds::from_integer(0);
    let TransitionSource::Clip {
        asset: old_asset,
        src_in: old_src_in,
        src_out: old_src_out,
        ..
    } = old_side
    else {
        return false;
    };
    let Some((clip_index, clip_asset, old_in, old_out)) = old_clip else {
        return false;
    };
    if *old_asset != clip_asset {
        return false;
    }
    let old_seam = if outgoing { *old_src_in } else { *old_src_out };
    if old_seam != if outgoing { old_out } else { old_in } {
        // Not contiguous before clamping: leave the invalid input for
        // validation instead of inventing a seam.
        return false;
    }
    if drop[clip_index] {
        notes.push(format!(
            "transition #{id}: clip side lost its neighbour — dropped"
        ));
        return true;
    }
    let Some((current_asset, current_out, current_in)) = current else {
        return false;
    };
    if current_asset != *old_asset {
        return false;
    }
    let seam = if outgoing { current_out } else { current_in };
    let TransitionSource::Clip {
        asset,
        src_in,
        src_out,
        ..
    } = side
    else {
        return false;
    };
    if *asset != current_asset {
        return false;
    }
    let Some(span) = checked_sub(src_out, src_in) else {
        notes.push(format!(
            "transition #{id}: source span overflowed — dropped"
        ));
        return true;
    };
    let (new_in, new_out) = if outgoing {
        (Some(seam), checked_add(&seam, &span))
    } else {
        (checked_sub(&seam, &span), Some(seam))
    };
    let (Some(new_in), Some(new_out)) = (new_in, new_out) else {
        notes.push(format!(
            "transition #{id}: source span overflowed — dropped"
        ));
        return true;
    };
    if new_in < zero || media(*asset).is_some_and(|d| new_out > d) {
        notes.push(format!(
            "transition #{id}: source span outside the media — dropped"
        ));
        return true;
    }
    if new_in != *src_in || new_out != *src_out {
        *src_in = new_in;
        *src_out = new_out;
        notes.push(format!("transition #{id}: source span aligned to its clip"));
    }
    false
}

/// Whether `side` is the clip side of an owned full-fade span: the consumed
/// clip's id against a black opposite side. `Project::invariants` exempts it
/// from matching a live neighbour, so clamping must leave its source span
/// alone instead of aligning or dropping it against a neighbouring clip.
fn is_owned_full_fade_side(side: &TransitionSource, other: &TransitionSource) -> bool {
    matches!(side, TransitionSource::Clip { owner: Some(_), .. })
        && matches!(other, TransitionSource::Black)
}

/// Keep each transition clip side anchored to the adjacent clip boundary
/// after clip source snapping. The grid snap can move `asset_out`/`asset_in`
/// while the transition side kept its old anchor; shift the side's whole
/// source window (preserving its rate) to match, or drop the transition when
/// the shifted window would leave the source bounds / media. Owned full-fade
/// spans are exempt: they answer for a consumed clip id, not a live neighbour.
fn align_transition_sources(
    track: &mut Track,
    old_segments: &[Segment],
    drop: &mut [bool],
    media: &dyn Fn(u32) -> Option<Seconds>,
    notes: &mut Vec<String>,
) {
    for i in 0..track.segments.len() {
        if drop[i] {
            continue;
        }
        let Some(Segment::Transition(old_tr)) = old_segments.get(i) else {
            continue;
        };
        let old_prev = neighbour_clip(old_segments, i, true);
        let old_next = neighbour_clip(old_segments, i, false);
        let prev_current = current_clip(&track.segments, drop, old_prev);
        let next_current = current_clip(&track.segments, drop, old_next);
        let Some(Segment::Transition(tr)) = track.segments.get_mut(i) else {
            continue;
        };
        let id = tr.id;
        let owned_a = is_owned_full_fade_side(&tr.a, &tr.b);
        let owned_b = is_owned_full_fade_side(&tr.b, &tr.a);
        let drop_a = !owned_a
            && align_side(
                id,
                true,
                &mut tr.a,
                &old_tr.a,
                old_prev,
                prev_current,
                drop,
                media,
                notes,
            );
        let drop_b = !owned_b
            && align_side(
                id,
                false,
                &mut tr.b,
                &old_tr.b,
                old_next,
                next_current,
                drop,
                media,
                notes,
            );
        if drop_a || drop_b {
            drop[i] = true;
        }
    }
}

fn clamp_clip_segment(
    c: &mut Clip,
    media: &dyn Fn(u32) -> Option<Seconds>,
    fps: Seconds,
    zero: Seconds,
    notes: &mut Vec<String>,
) -> bool {
    let Some(d) = media(c.asset) else {
        return true;
    };
    // Keep the source range inside [0, media]: a negative in-point (an EDL
    // source TC before its offset, say) reads before the file start.
    let in_ = c.asset_in.max(zero);
    let out = c.asset_out.min(d);
    let (frames, new_out) = clamp_clip_out(in_, c.speed, out, d, fps);
    if !frames.map_or(out > in_, |frames| frames >= 1) {
        notes.push(format!("clip #{}: holds no whole frame — dropped", c.id));
        return false;
    }
    if in_ != c.asset_in {
        notes.push(format!(
            "clip #{}: in {} → {}",
            c.id,
            format_seconds(&c.asset_in),
            format_seconds(&in_)
        ));
    }
    if new_out != c.asset_out {
        notes.push(format!(
            "clip #{}: out {} → {}",
            c.id,
            format_seconds(&c.asset_out),
            format_seconds(&new_out)
        ));
    }
    c.asset_in = in_;
    c.asset_out = new_out;
    true
}

fn clamp_transition_segment(
    t: &mut Transition,
    media: &dyn Fn(u32) -> Option<Seconds>,
    fps: Seconds,
    frame_secs: &dyn Fn(i64) -> Option<Seconds>,
    notes: &mut Vec<String>,
) -> bool {
    let id = t.id;
    let old_dur = t.dur;
    // The duration lands on the frame grid; each source span stays inside its
    // media at the same rate.
    match whole_frames(t.dur, fps) {
        Some(frames) if frames < 1 => {
            notes.push(format!("transition #{id}: holds no whole frame — dropped"));
            return false;
        }
        Some(frames) => {
            if let Some(dur) = frame_secs(frames) {
                if dur != t.dur {
                    notes.push(format!(
                        "transition #{id}: dur {} → {}",
                        format_seconds(&t.dur),
                        format_seconds(&dur)
                    ));
                }
                t.dur = dur;
            }
        }
        // A frame below the `Rational64` grid: `t.dur` is already the closest
        // expressible duration.
        None => {}
    }
    let mut outside = false;
    let mut clamped = false;
    for (keep_out, side) in [(true, &mut t.a), (false, &mut t.b)] {
        match clamp_transition_side(side, old_dur, t.dur, media, keep_out) {
            SideClamp::Outside => {
                outside = true;
                break;
            }
            SideClamp::Clamped => clamped = true,
            SideClamp::Kept => {}
        }
    }
    if outside {
        notes.push(format!(
            "transition #{id}: source span outside the media — dropped"
        ));
        return false;
    }
    if clamped {
        notes.push(format!(
            "transition #{id}: source span clamped inside the media"
        ));
    }
    true
}

/// Keep one track's clips inside their media and on the frame grid. The
/// source range is clamped to `[0, media]` (in-point ≥ 0, out-point ≤ the
/// media's duration), then the timeline duration is snapped to whole frames
/// (rounded, falling back to the floor when rounding would run past the media
/// end). A clip shorter than one frame is dropped.
/// `media` maps an asset id to its duration; `fps` is the timeline's frame
/// rate. Returns one note per adjusted or dropped clip.
///
/// Every write path needs this: a Kdenlive rate conform can round an out-point
/// a hair past the file's end, and `reconstruct` snaps a rendered file's end up
/// to the project grid. Either way a clip would read past EOF (the export falls
/// short) and leave a fractional boundary for `snap` to land on the wrong side
/// of.
pub fn clamp_to_media(
    track: &mut Track,
    media: &dyn Fn(u32) -> Option<Seconds>,
    fps: Seconds,
) -> Vec<String> {
    let mut notes = Vec::new();
    if fps <= Seconds::from_integer(0) {
        return notes;
    }
    let zero = Seconds::from_integer(0);
    // None when the frame grid is finer than `Ratio<i64>` can encode; the
    // caller keeps the media-clamped value, the closest expressible one.
    let frame_secs = |n: i64| checked_frames_to_seconds(n, fps);
    let old_segments = track.segments.clone();
    let mut drop = vec![false; track.segments.len()];
    for (index, segment) in track.segments.iter_mut().enumerate() {
        let keep = match segment {
            // A non-positive speed has no sane clamp — leave it for
            // `validate()` to reject rather than dividing by zero here.
            Segment::Clip(c) if c.speed <= zero => true,
            Segment::Clip(c) => clamp_clip_segment(c, media, fps, zero, &mut notes),
            Segment::Transition(t) => {
                clamp_transition_segment(t, media, fps, &frame_secs, &mut notes)
            }
            Segment::Text(t) => {
                snap_named_duration(&mut t.duration, "text", t.id, fps, &frame_secs, &mut notes)
            }
            Segment::Adjustment(a) => snap_named_duration(
                &mut a.duration,
                "adjustment",
                a.id,
                fps,
                &frame_secs,
                &mut notes,
            ),
            Segment::Sequence(n) => clamp_nested_duration(n, fps, &frame_secs, &mut notes),
            Segment::Gap(_) => true,
        };
        if !keep {
            drop[index] = true;
        }
    }
    align_transition_sources(track, &old_segments, &mut drop, media, &mut notes);
    if drop.iter().any(|&d| d) {
        let mut i = 0;
        track.segments.retain(|_| {
            let keep = !drop[i];
            i += 1;
            keep
        });
        fold_adjacent_gaps(track);
    }
    notes
}

/// Snap one named segment's duration onto the frame grid, or report/drop a
/// sub-frame stump. Shared by text and adjustment layers.
fn snap_named_duration(
    duration: &mut Seconds,
    label: &str,
    id: u32,
    fps: Seconds,
    frame_secs: &dyn Fn(i64) -> Option<Seconds>,
    notes: &mut Vec<String>,
) -> bool {
    match whole_frames(*duration, fps) {
        Some(frames) if frames < 1 => {
            notes.push(format!("{label} #{id}: holds no whole frame — dropped"));
            false
        }
        Some(frames) => {
            if let Some(dur) = frame_secs(frames)
                && dur != *duration
            {
                notes.push(format!(
                    "{label} #{id}: dur {} → {}",
                    format_seconds(duration),
                    format_seconds(&dur)
                ));
                *duration = dur;
            }
            true
        }
        // A frame below the `Rational64` grid: the duration is already the
        // closest expressible one.
        None => true,
    }
}

/// Clamp a track's source spans to its media without a frame grid. A
/// rate-less sequence has no frame duration to snap against, but a save must
/// still not write a clip reading past EOF; this is the media half of
/// [`clamp_to_media`]. Returns one note per adjusted or dropped segment.
pub(crate) fn clamp_sources_to_media(
    track: &mut Track,
    media: &dyn Fn(u32) -> Option<Seconds>,
) -> Vec<String> {
    let mut notes = Vec::new();
    let before_len = track.segments.len();
    let zero = Seconds::from_integer(0);
    track.segments.retain_mut(|seg| match seg {
        // A non-positive speed has no sane clamp — leave it for `validate()`
        // to reject rather than dividing by zero here.
        Segment::Clip(c) if c.speed <= zero => true,
        Segment::Clip(c) => {
            let Some(d) = media(c.asset) else {
                return true;
            };
            let in_ = c.asset_in.max(zero);
            let out = c.asset_out.min(d);
            if out <= in_ {
                notes.push(format!(
                    "clip #{}: source span outside the media — dropped",
                    c.id
                ));
                return false;
            }
            if in_ != c.asset_in {
                notes.push(format!(
                    "clip #{}: in {} → {}",
                    c.id,
                    format_seconds(&c.asset_in),
                    format_seconds(&in_)
                ));
            }
            if out != c.asset_out {
                notes.push(format!(
                    "clip #{}: out {} → {}",
                    c.id,
                    format_seconds(&c.asset_out),
                    format_seconds(&out)
                ));
            }
            c.asset_in = in_;
            c.asset_out = out;
            true
        }
        Segment::Transition(t) => {
            let id = t.id;
            let mut outside = false;
            let mut clamped = false;
            for side in [&mut t.a, &mut t.b] {
                let TransitionSource::Clip {
                    asset,
                    src_in,
                    src_out,
                    ..
                } = side
                else {
                    continue;
                };
                let Some(d) = media(*asset) else {
                    continue;
                };
                let in_ = (*src_in).max(zero);
                let out = (*src_out).min(d);
                if out <= in_ {
                    outside = true;
                    break;
                }
                clamped |= in_ != *src_in || out != *src_out;
                *src_in = in_;
                *src_out = out;
            }
            if outside {
                notes.push(format!(
                    "transition #{id}: source span outside the media — dropped"
                ));
                return false;
            }
            if clamped {
                notes.push(format!(
                    "transition #{id}: source span clamped inside the media"
                ));
            }
            true
        }
        Segment::Text(_) => true,
        Segment::Adjustment(_) => true,
        Segment::Sequence(_) => true,
        Segment::Gap(_) => true,
    });
    if track.segments.len() != before_len {
        fold_adjacent_gaps(track);
    }
    notes
}

/// Snap a track's segment boundaries back onto the project frame grid and drop
/// any segment that collapses to under one frame (a "stump"), coalescing the
/// gaps a drop leaves adjacent. Boundaries snap *cumulatively*, so each cut
/// stays within half a frame of where it was rather than drifting with the sum
/// of per-segment rounding. Returns the cleaned segments and how many were
/// dropped.
///
/// Repairs a project that accumulated sub-frame drift (an older lossy undo
/// `Atom` could do this; fractional boundaries then made `snap` land edits on
/// the wrong segment). `nile purge-stumps` / `:purge`.
pub fn purge_stumps(track: &Track, fps: Seconds) -> (Vec<Segment>, usize) {
    if fps <= Seconds::from_integer(0) {
        return (track.segments.clone(), 0);
    }
    let frame = Seconds::from_integer(1) / fps;
    let snap = |t: Seconds| match whole_frames(t, fps) {
        Some(frames) => checked_frames_to_seconds(frames, fps).unwrap_or(t),
        // A frame below the `Rational64` grid: the position is already the
        // closest expressible one.
        None => t,
    };
    let mut pos = Seconds::from_integer(0);
    let mut out: Vec<Segment> = Vec::with_capacity(track.segments.len());
    let mut dropped = 0usize;
    for seg in &track.segments {
        let end = snap(pos + seg.duration());
        let dur = end - pos;
        if dur < frame {
            dropped += 1;
            continue;
        }
        let cleaned = match seg {
            Segment::Clip(c) => Segment::Clip(Clip {
                id: c.id,
                asset: c.asset,
                asset_in: c.asset_in,
                asset_out: source_time(c.asset_in, c.speed, dur),
                speed: c.speed,
                effects: c.effects.clone(),
                link: c.link,
            }),
            Segment::Gap(_) => Segment::Gap(Gap { duration: dur }),
            Segment::Transition(t) => {
                let mut t = t.clone();
                t.dur = dur;
                Segment::Transition(t)
            }
            Segment::Text(t) => {
                let mut t = t.clone();
                t.duration = dur;
                Segment::Text(t)
            }
            Segment::Adjustment(a) => {
                let mut a = a.clone();
                a.duration = dur;
                Segment::Adjustment(a)
            }
            Segment::Sequence(n) => {
                let mut n = n.clone();
                if let Some(out) = checked_add(&n.sequence_in, &dur) {
                    n.sequence_out = out;
                }
                Segment::Sequence(n)
            }
        };
        // Dropping a stump can leave two gaps adjacent; fold them.
        if let (Segment::Gap(g), Some(Segment::Gap(prev))) = (&cleaned, out.last_mut()) {
            prev.duration += g.duration;
        } else {
            out.push(cleaned);
        }
        pos = end;
    }
    (out, dropped)
}

/// Re-anchor or drop timeline annotations after a clamp changed the tracks
/// they point at (e.g. a newly adopted frame grid shortened a clip). Sequence
/// and source anchors pass through untouched.
pub(crate) fn clamp_annotations(
    project: &mut Project,
    before_tracks: &[crate::timeline::Track],
) -> Vec<String> {
    let sequence = project.active_id();
    let before: Vec<_> = project.annotations_for(sequence).cloned().collect();
    let (after, warnings) =
        crate::annotation::reanchor_timeline(&before, before_tracks, &project.timeline.tracks);
    project.replace_annotations(sequence, after);
    warnings
}

/// Clamp the active sequence's tracks to its media and frame grid, without
/// the cross-sequence nested-window pass. Returns one note per repair.
fn clamp_active_tracks(project: &mut Project) -> Vec<String> {
    // The first video track is the master sequence: a hand-edited flag cannot
    // opt it out of its own ripple. A repair is a model write, so it must be
    // reported for the save-time revision bump.
    let mut notes = Vec::new();
    if let Some((index, track)) = project
        .timeline
        .tracks
        .iter_mut()
        .enumerate()
        .find(|(_, track)| track.kind == crate::timeline::TrackKind::Video)
        && !track.sync
    {
        track.sync = true;
        notes.push(format!("track {}: sync restored (master)", index + 1));
    }
    let durations: Vec<(u32, Seconds)> = project
        .media
        .iter()
        // A still image has no source timeline; its clip span is the chosen
        // still length, so there is no media EOF to clamp to.
        .filter(|asset| !asset.is_image())
        .filter_map(|asset| asset.duration().map(|duration| (asset.id, duration)))
        .collect();
    let duration = |id: u32| {
        durations
            .iter()
            .find_map(|(asset, duration)| (*asset == id).then_some(*duration))
    };
    let Some(fps) = project.fps else {
        // No frame rate means no frame grid or playhead frame, but the
        // source bounds still have to stay inside the media.
        notes.extend(
            project
                .timeline
                .tracks
                .iter_mut()
                .flat_map(|t| clamp_sources_to_media(t, &duration)),
        );
        return notes;
    };
    notes.extend(
        project
            .timeline
            .tracks
            .iter_mut()
            .flat_map(|t| clamp_to_media(t, &duration, fps)),
    );
    notes
}

/// Clamp every track of `project` to its media and frame grid. The one entry
/// point the write paths share: imports and `purge-stumps` call it before
/// saving, and `History::apply` calls it after every batch, so a recorded
/// change can never leave a clip reading past EOF.
pub fn clamp_project(project: &mut Project) -> Vec<String> {
    let mut notes = clamp_active_tracks(project);
    clamp_active_nested(project, &mut notes);
    notes
}

/// Clamp every sequence, not only the active one, and restore the active
/// sequence. `Document::save` uses this so a switch cannot leave another
/// timeline with a clip reading past EOF (its stored state is still written to
/// the file). Each clamped sequence's timeline annotations are reconciled
/// against its before/after tracks (re-anchored or dropped, like an undoable
/// edit), so a clamp cannot leave a dangling anchor that validation refuses.
/// Nested-sequence windows run after every track pass, children first, so a
/// child timeline shortened by its own clamp bounds its parents. Each
/// sequence's stored playhead is clamped to `[0, last_frame]` too: a negative
/// cursor serializes as `"-5/1"`, which `parse_rate` refuses, so the file
/// would not load again. The cursor is session state, so that repair adds no
/// note and never bumps the revision on its own.
pub fn clamp_project_all(project: &mut Project) -> Vec<String> {
    let active = project.active_id();
    let ids: Vec<u32> = project.sequences.iter().map(|s| s.id).collect();
    let mut notes = Vec::new();
    // Leave an invalid project (empty sequence list or missing active id) to
    // `validate()` so a save refuses with a typed error instead of panicking.
    if !ids.contains(&active) {
        return notes;
    }
    // First pass: every sequence's media/source clamp.
    let mut after_tracks: BTreeMap<u32, Vec<crate::timeline::Track>> = BTreeMap::new();
    for id in &ids {
        if project.select_sequence(*id).is_err() {
            continue;
        }
        let before_tracks = project.timeline.tracks.clone();
        notes.extend(clamp_active_tracks(project));
        if project.timeline.tracks != before_tracks {
            notes.extend(clamp_annotations(project, &before_tracks));
        }
        after_tracks.insert(*id, project.timeline.tracks.clone());
    }
    // Second pass: nested windows, children before parents, updating each
    // sequence's end so a parent sees the child's post-clamp length.
    let mut ends = sequence_ends(project);
    for id in nested_postorder(project) {
        let changed = {
            let Some(sequence) = project.sequence_mut(id) else {
                continue;
            };
            let target_end = |target: u32| ends.get(&target).copied();
            let fps = sequence.fps;
            let mut changed = false;
            for track in &mut sequence.timeline.tracks {
                changed |= clamp_nested_sources(track, &target_end, fps, &mut notes);
            }
            changed
        };
        if changed && let Some(end) = project.sequence(id).and_then(checked_sequence_end) {
            ends.insert(id, end);
        }
    }
    // Third pass: re-anchor annotations for nested-window edits and clamp
    // cursors against the final timeline lengths.
    for id in ids {
        if project.select_sequence(id).is_err() {
            continue;
        }
        if let Some(before) = after_tracks.get(&id)
            && project.timeline.tracks != *before
        {
            notes.extend(clamp_annotations(project, before));
        }
        let last = project.last_frame();
        // Both ends: a negative rational serializes but cannot be read back.
        let cursor = crate::project::SequenceCursor::clamped(project.playhead, last);
        project.playhead = cursor.get();
    }
    let _ = project.select_sequence(active);
    notes
}
