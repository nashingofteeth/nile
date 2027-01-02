//! Resolve an output frame's reported leaf back into the project through its
//! root-to-leaf nesting chain.
//!
//! Leaf segment ids are scoped per sequence, so a root clip #1 and a child
//! clip #1 collide. The report's [`SegmentOrigin`] chain names each nested
//! segment crossed and the leaf sequence; walking the live project with that
//! chain picks the exact clip and maps root timeline time to the leaf clip's
//! own local time, plus every adjustment stack in flatten order.

use crate::flatten::SegmentOrigin;
use crate::project::{Project, Sequence};
use crate::time::{Seconds, checked_add, checked_sub};
use crate::timeline::{Clip, Effect, NestedSequence, Segment};

use super::geometry::adjustment_chains_at;

/// A located clip plus the geometry context needed by CV checks.
pub(super) struct ResolvedClip<'a> {
    /// The real leaf clip in its owning sequence.
    pub clip: &'a Clip,
    /// Active adjustment stacks in export order (bottom to top), from the
    /// leaf sequence upward through every nested ancestor.
    pub adjustments: Vec<Vec<Effect>>,
    /// `clip_local(root_time) = root_time + delta`.
    delta: Seconds,
}

impl ResolvedClip<'_> {
    /// Root timeline time mapped to clip-local timeline time for effects.
    pub fn clip_local_at(&self, root_time: Seconds) -> Option<Seconds> {
        checked_add(&root_time, &self.delta)
    }

    /// The affine mapping constant: `clip_local = root_time + delta`.
    pub(super) fn delta(&self) -> Seconds {
        self.delta
    }
}

/// Walk `origin` from `root` and locate `clip_id` at `root_timeline`.
pub(super) fn resolve_clip_at<'a>(
    project: &'a Project,
    root: u32,
    origin: Option<&SegmentOrigin>,
    clip_id: u32,
    root_timeline: Seconds,
) -> Result<ResolvedClip<'a>, String> {
    let zero = Seconds::from_integer(0);
    let leaf_sequence = origin.map_or(root, |origin| origin.sequence);
    let leaf_segment = origin.map_or(clip_id, |origin| origin.segment);
    let steps = origin.map_or(&[][..], |origin| origin.nested.as_slice());
    let mut sequence_id = root;
    let mut time = root_timeline;
    let mut ancestors = Vec::with_capacity(steps.len());
    for step in steps {
        let sequence = project
            .sequence(sequence_id)
            .ok_or_else(|| format!("sequence #{sequence_id} not found"))?;
        let (nested, track_index, start) =
            find_nested(sequence, step.segment).ok_or_else(|| {
                format!(
                    "nested segment #{} is not in sequence #{sequence_id}",
                    step.segment
                )
            })?;
        if nested.sequence != step.sequence {
            return Err(format!(
                "nested segment #{} in sequence #{sequence_id} targets sequence #{}, not #{}",
                step.segment, nested.sequence, step.sequence
            ));
        }
        let local = checked_sub(&time, &start).ok_or_else(|| {
            format!(
                "frame time is before nested segment #{} in sequence #{sequence_id}",
                step.segment
            )
        })?;
        let duration = nested
            .checked_duration()
            .ok_or_else(|| format!("nested segment #{} window overflows", step.segment))?;
        if local < zero || local >= duration {
            return Err(format!(
                "frame is outside nested segment #{} in sequence #{sequence_id}",
                step.segment
            ));
        }
        let child_time = checked_add(&nested.sequence_in, &local)
            .ok_or_else(|| "nested time mapping overflowed".to_string())?;
        ancestors.push((sequence_id, track_index, time));
        sequence_id = step.sequence;
        time = child_time;
    }
    if sequence_id != leaf_sequence {
        return Err(format!(
            "nesting chain ends at sequence #{sequence_id}, not #{leaf_sequence}"
        ));
    }
    let leaf = project
        .sequence(leaf_sequence)
        .ok_or_else(|| format!("sequence #{leaf_sequence} not found"))?;
    let (clip, track_index, clip_start) = find_clip(leaf, leaf_segment)
        .ok_or_else(|| format!("clip #{leaf_segment} is not in sequence #{leaf_sequence}"))?;
    let offset = checked_sub(&time, &clip_start).ok_or_else(|| {
        format!("frame time is before clip #{leaf_segment} in sequence #{leaf_sequence}")
    })?;
    let duration = clip
        .checked_duration()
        .ok_or_else(|| format!("clip #{leaf_segment} duration overflows"))?;
    if offset < zero || offset >= duration {
        return Err(format!(
            "frame is outside clip #{leaf_segment} in sequence #{leaf_sequence}"
        ));
    }
    let mut adjustments = adjustment_chains_at(leaf, track_index, time);
    for (ancestor_id, track_index, ancestor_time) in ancestors.into_iter().rev() {
        let ancestor = project
            .sequence(ancestor_id)
            .ok_or_else(|| format!("sequence #{ancestor_id} not found"))?;
        adjustments.extend(adjustment_chains_at(ancestor, track_index, ancestor_time));
    }
    let delta = checked_sub(&offset, &root_timeline)
        .ok_or_else(|| "clip-local time mapping overflowed".to_string())?;
    Ok(ResolvedClip {
        clip,
        adjustments,
        delta,
    })
}

fn find_nested(sequence: &Sequence, id: u32) -> Option<(&NestedSequence, usize, Seconds)> {
    for (track_index, track) in sequence.timeline.tracks.iter().enumerate() {
        for (index, segment) in track.segments.iter().enumerate() {
            if let Segment::Sequence(nested) = segment
                && nested.id == id
            {
                return Some((nested, track_index, track.start_of(index)));
            }
        }
    }
    None
}

fn find_clip(sequence: &Sequence, id: u32) -> Option<(&Clip, usize, Seconds)> {
    for (track_index, track) in sequence.timeline.tracks.iter().enumerate() {
        for (index, segment) in track.segments.iter().enumerate() {
            if let Segment::Clip(clip) = segment
                && clip.id == id
            {
                return Some((clip, track_index, track.start_of(index)));
            }
        }
    }
    None
}
