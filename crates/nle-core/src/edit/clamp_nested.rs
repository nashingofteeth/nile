//! Nested-sequence window clamping: child-before-parent bounds plus frame-grid
//! snapping, split out of `clamp.rs` to keep both files inside the line budget.

use std::collections::{BTreeMap, BTreeSet};

use crate::project::Project;
use crate::time::{Seconds, checked_add, checked_frames_to_seconds, format_seconds, whole_frames};
use crate::timeline::{Segment, Track};

use super::clamp::fold_adjacent_gaps;

/// The checked timeline length of a sequence, or `None` when a partial sum
/// overflows the exact rational.
pub(crate) fn checked_sequence_end(sequence: &crate::project::Sequence) -> Option<Seconds> {
    sequence
        .timeline
        .tracks
        .iter()
        .try_fold(Seconds::from_integer(0), |acc, track| {
            let len = track.checked_end()?;
            Some(if len > acc { len } else { acc })
        })
}

/// Clamp every nested-sequence window on `track` to `[0, target_end]`, where
/// `target_end` answers the referenced sequence's timeline length. A window
/// that lands empty or whose exact arithmetic overflows is dropped and
/// reported. Returns true when the track changed; coalesces gaps a drop left
/// adjacent.
pub(crate) fn clamp_nested_sources(
    track: &mut Track,
    target_end: &dyn Fn(u32) -> Option<Seconds>,
    fps: Option<Seconds>,
    notes: &mut Vec<String>,
) -> bool {
    let zero = Seconds::from_integer(0);
    let before_len = track.segments.len();
    let mut changed = false;
    track.segments.retain_mut(|seg| {
        let Segment::Sequence(nested) = seg else {
            return true;
        };
        let Some(end) = target_end(nested.sequence) else {
            return true;
        };
        if nested.checked_duration().is_none() {
            notes.push(format!(
                "nested sequence #{}: window overflows — dropped",
                nested.id
            ));
            changed = true;
            return false;
        }
        let before = nested.clone();
        let in_ = nested.sequence_in.max(zero);
        let out = nested.sequence_out.min(end);
        if out <= in_ {
            notes.push(format!(
                "nested sequence #{}: window outside sequence #{} — dropped",
                nested.id, nested.sequence
            ));
            changed = true;
            return false;
        }
        if in_ != nested.sequence_in {
            notes.push(format!(
                "nested sequence #{}: in {} → {}",
                nested.id,
                format_seconds(&nested.sequence_in),
                format_seconds(&in_)
            ));
            nested.sequence_in = in_;
        }
        if out != nested.sequence_out {
            notes.push(format!(
                "nested sequence #{}: out {} → {}",
                nested.id,
                format_seconds(&nested.sequence_out),
                format_seconds(&out)
            ));
            nested.sequence_out = out;
        }
        if let Some(fps) = fps.filter(|fps| *fps > zero) {
            let frame_secs = |n| checked_frames_to_seconds(n, fps);
            if !clamp_nested_duration(nested, fps, &frame_secs, notes) {
                changed = true;
                return false;
            }
        }
        if *nested != before {
            changed = true;
        }
        true
    });
    if track.segments.len() != before_len {
        fold_adjacent_gaps(track);
    }
    changed
}

/// Snap a nested window's duration onto the frame grid, keeping its in-point
/// and clamping the resulting out-point back inside the original window so a
/// round-up never reads past the referenced child. A sub-frame or overflowing
/// window is dropped. Child-end bounds are enforced by `clamp_nested_sources`
/// once the whole sequence table is known.
pub(super) fn clamp_nested_duration(
    n: &mut crate::timeline::NestedSequence,
    fps: Seconds,
    frame_secs: &dyn Fn(i64) -> Option<Seconds>,
    notes: &mut Vec<String>,
) -> bool {
    let Some(span) = n.checked_duration() else {
        notes.push(format!(
            "nested sequence #{}: window overflows — dropped",
            n.id
        ));
        return false;
    };
    if span <= Seconds::from_integer(0) {
        notes.push(format!(
            "nested sequence #{}: non-positive window — dropped",
            n.id
        ));
        return false;
    }
    let dur = match whole_frames(span, fps) {
        Some(frames) if frames < 1 => {
            notes.push(format!(
                "nested sequence #{}: holds no whole frame — dropped",
                n.id
            ));
            return false;
        }
        Some(frames) => {
            let closest = frame_secs(frames).unwrap_or(span);
            if closest <= span {
                closest
            } else if frames >= 2 {
                frame_secs(frames - 1).unwrap_or(span)
            } else {
                notes.push(format!(
                    "nested sequence #{}: holds no whole frame — dropped",
                    n.id
                ));
                return false;
            }
        }
        // A frame below the `Rational64` grid: keep the closest expressible
        // window and let the checked sum below decide.
        None => span,
    };
    if let Some(out) = checked_add(&n.sequence_in, &dur)
        && out != n.sequence_out
    {
        notes.push(format!(
            "nested sequence #{}: out {} → {}",
            n.id,
            format_seconds(&n.sequence_out),
            format_seconds(&out)
        ));
        n.sequence_out = out;
    }
    true
}

pub(super) fn sequence_ends(project: &Project) -> BTreeMap<u32, Seconds> {
    project
        .sequences
        .iter()
        .filter_map(|sequence| Some((sequence.id, checked_sequence_end(sequence)?)))
        .collect()
}

/// Clamp the active sequence's nested windows to the current child ends.
pub(super) fn clamp_active_nested(project: &mut Project, notes: &mut Vec<String>) -> bool {
    let ends = sequence_ends(project);
    let target_end = |id: u32| ends.get(&id).copied();
    let fps = project.fps;
    let mut changed = false;
    for track in &mut project.timeline.tracks {
        changed |= clamp_nested_sources(track, &target_end, fps, notes);
    }
    changed
}

/// Child-before-parent order for nested references. A malformed cycle is left
/// for `validate` to reject (visiting skips an in-progress sequence).
pub(super) fn nested_postorder(project: &Project) -> Vec<u32> {
    fn visit(
        project: &Project,
        id: u32,
        visiting: &mut BTreeSet<u32>,
        done: &mut BTreeSet<u32>,
        order: &mut Vec<u32>,
    ) {
        if done.contains(&id) || !visiting.insert(id) {
            return;
        }
        if let Some(sequence) = project.sequence(id) {
            for track in &sequence.timeline.tracks {
                for segment in &track.segments {
                    if let Segment::Sequence(nested) = segment {
                        visit(project, nested.sequence, visiting, done, order);
                    }
                }
            }
        }
        visiting.remove(&id);
        done.insert(id);
        order.push(id);
    }
    let mut visiting = BTreeSet::new();
    let mut done = BTreeSet::new();
    let mut order = Vec::with_capacity(project.sequences.len());
    for sequence in &project.sequences {
        visit(project, sequence.id, &mut visiting, &mut done, &mut order);
    }
    order
}
