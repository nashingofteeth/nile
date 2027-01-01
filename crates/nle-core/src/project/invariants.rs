//! One executable verifier for the model invariants documented in
//! `AGENTS.md` and `docs/pitfalls/**`.
//!
//! `Project::validate` checks structure/references; `invariants()` adds the
//! cross-cutting edit rules (clamped media, no adjacent gaps, transition-side
//! continuity/rates and per-sequence playhead bounds) so tests,
//! `debug_assert`s and future `nile verify` paths share one contract.

use thiserror::Error;

use super::Project;
use crate::time::Seconds;
use crate::timeline::{Effect, Segment, TransitionSource};

/// A violated model invariant, with the sequence/track/segment context.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct InvariantError(pub String);

impl Project {
    /// Check every structural and edit invariant in one place.
    pub fn invariants(&self) -> Result<(), InvariantError> {
        self.invariants_impl(true, true)
    }

    /// Edit-time invariants: the same checks minus the stored-playhead bound
    /// and annotation validation, because a shortening edit may leave the
    /// persisted cursor stale until the front-end writes its landing frame
    /// (`Document::save` clamps it), and a deferred batch may transiently
    /// dangle an annotation that a later child repairs.
    pub(crate) fn invariants_for_edit(&self) -> Result<(), InvariantError> {
        self.invariants_impl(false, false)
    }

    fn invariants_impl(
        &self,
        check_playhead: bool,
        check_annotations: bool,
    ) -> Result<(), InvariantError> {
        let validation = if check_annotations {
            self.validate()
        } else {
            self.validate_without_annotations()
        };
        validation.map_err(|e| InvariantError(format!("validation: {e}")))?;
        self.check_source_bounds()
            .map_err(|e| InvariantError(format!("media bounds: {e}")))?;
        for sequence in &self.sequences {
            let zero = Seconds::from_integer(0);
            if check_playhead
                && (sequence.playhead < zero || sequence.playhead > sequence.last_frame())
            {
                return Err(InvariantError(format!(
                    "sequence #{}: playhead {} outside 0..={}",
                    sequence.id,
                    crate::time::format_seconds(&sequence.playhead),
                    crate::time::format_seconds(&sequence.last_frame())
                )));
            }
            for (ti, track) in sequence.timeline.tracks.iter().enumerate() {
                let mut prev_gap = false;
                for (si, segment) in track.segments.iter().enumerate() {
                    let where_ = format!("sequence #{} track {ti} segment {si}", sequence.id);
                    let gap = matches!(segment, Segment::Gap(_));
                    if gap && prev_gap {
                        return Err(InvariantError(format!("{where_}: adjacent gaps")));
                    }
                    prev_gap = gap;
                    if let Segment::Transition(tr) = segment {
                        check_transition(&where_, tr, si, track.segments.as_slice())?;
                    }
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Side {
    Outgoing,
    Incoming,
}

struct SideCheck<'a> {
    where_: &'a str,
    name: &'a str,
    side: &'a TransitionSource,
    dur: Seconds,
    neighbour: Option<&'a Segment>,
    direction: Side,
    other_black: bool,
    other_side_has_clip: bool,
    segments: &'a [Segment],
}

/// Enforce the transition-only/owner rule shared by project validation and
/// edit planners: a full-fade span whose clip side has no live neighbour must
/// carry the consumed clip's id, and only such a span may carry one.
pub(crate) fn check_transition_owner(
    tr: &crate::timeline::Transition,
    prev: Option<&Segment>,
    next: Option<&Segment>,
) -> Result<(), String> {
    let transition_only = tr.is_transition_only(prev, next);
    for side in [&tr.a, &tr.b] {
        let TransitionSource::Clip { owner, .. } = side else {
            continue;
        };
        match (transition_only, owner) {
            (true, Some(_)) | (false, None) => {}
            (true, None) => {
                return Err(format!(
                    "transition #{}: full-fade span is missing the consumed clip id",
                    tr.id
                ));
            }
            (false, Some(_)) => {
                return Err(format!(
                    "transition #{}: only a full-fade span may own a clip id",
                    tr.id
                ));
            }
        }
    }
    Ok(())
}

/// Check one transition index against its current track segments. Used by
/// edit planners that splice a track and need to refuse only a surviving
/// blend whose neighbour or full-fade ownership requirement is broken.
pub(crate) fn check_transition_at(
    segments: &[crate::timeline::Segment],
    si: usize,
) -> Result<(), InvariantError> {
    match segments.get(si) {
        Some(crate::timeline::Segment::Transition(tr)) => check_transition("", tr, si, segments),
        _ => Ok(()),
    }
}

/// Check every transition on one track slice.
pub(crate) fn check_track_transitions(
    segments: &[crate::timeline::Segment],
) -> Result<(), InvariantError> {
    for si in 0..segments.len() {
        if matches!(segments[si], crate::timeline::Segment::Transition(_)) {
            check_transition_at(segments, si)?;
        }
    }
    Ok(())
}

fn check_transition(
    where_: &str,
    tr: &crate::timeline::Transition,
    si: usize,
    segments: &[Segment],
) -> Result<(), InvariantError> {
    let prev = si.checked_sub(1).and_then(|i| segments.get(i));
    let next = segments.get(si + 1);
    check_transition_owner(tr, prev, next)
        .map_err(|message| InvariantError(format!("{where_}: {message}")))?;
    SideCheck {
        where_,
        name: "a",
        side: &tr.a,
        dur: tr.dur,
        neighbour: si.checked_sub(1).and_then(|i| segments.get(i)),
        direction: Side::Outgoing,
        other_black: matches!(tr.b, TransitionSource::Black),
        other_side_has_clip: matches!(segments.get(si + 1), Some(Segment::Clip(_))),
        segments,
    }
    .check()?;
    SideCheck {
        where_,
        name: "b",
        side: &tr.b,
        dur: tr.dur,
        neighbour: segments.get(si + 1),
        direction: Side::Incoming,
        other_black: matches!(tr.a, TransitionSource::Black),
        other_side_has_clip: si
            .checked_sub(1)
            .and_then(|i| segments.get(i))
            .is_some_and(|s| matches!(s, Segment::Clip(_))),
        segments,
    }
    .check()
}

impl SideCheck<'_> {
    fn check(self) -> Result<(), InvariantError> {
        let SideCheck {
            where_,
            name,
            side,
            dur,
            neighbour,
            direction,
            other_black,
            other_side_has_clip,
            segments,
        } = self;
        let side_rate = match side {
            TransitionSource::Clip { .. } => Some(side.checked_rate(dur).ok_or_else(|| {
                InvariantError(format!("{where_}: transition side {name} has no rate"))
            })?),
            TransitionSource::Black => None,
        };
        let neighbour_clip = match neighbour {
            Some(Segment::Clip(clip)) => Some(clip),
            _ => None,
        };
        let TransitionSource::Clip {
            asset,
            src_in,
            src_out,
            effects,
            owner,
        } = side
        else {
            if let Some(clip) = neighbour_clip {
                return Err(InvariantError(format!(
                    "{where_}: transition side {name} is black beside clip #{}",
                    clip.id
                )));
            }
            return Ok(());
        };
        // An owned full-fade span has no live neighbour to match, even when an
        // unrelated clip starts immediately after it. Validation already
        // checked the owner id is unique and belongs to a black-sided fade.
        if owner.is_some() && other_black {
            return Ok(());
        }
        // Keyed effects are refused adjacent to blends by `sync_effect_sides`;
        // skip only that synthetic state, catch every stale static effect list.
        let static_effects = |list: &[Effect]| -> Vec<Effect> {
            list.iter()
                .filter(|effect| !effect.is_keyed())
                .cloned()
                .collect()
        };
        let Some(clip) = neighbour_clip else {
            // Only a black-sided fade may consume a clip whole
            // (`transition_only_span`). A clip↔clip blend moved across a gap keeps
            // its side contiguous with its clip somewhere on the track; a hand-
            // edited side with no matching clip at all is still refused.
            if other_black {
                return Ok(());
            }
            // A clip↔clip blend may cross a gap toward the clip it moved
            // away from only when the other side still touches its clip and
            // the clip is the first non-gap segment in this direction.
            let matched = other_side_has_clip
                && match direction {
                    Side::Outgoing => neighbour_index_in(segments, neighbour)
                        .and_then(|i| first_clip_before(segments, i))
                        .is_some_and(|candidate| {
                            candidate.asset == *asset
                                && candidate.asset_out == *src_in
                                && Some(candidate.speed) == side_rate
                                && static_effects(&candidate.effects) == static_effects(effects)
                        }),
                    Side::Incoming => neighbour_index_in(segments, neighbour)
                        .and_then(|i| first_clip_after(segments, i))
                        .is_some_and(|candidate| {
                            candidate.asset == *asset
                                && candidate.asset_in == *src_out
                                && Some(candidate.speed) == side_rate
                                && static_effects(&candidate.effects) == static_effects(effects)
                        }),
                };
            if matched {
                return Ok(());
            }
            return Err(InvariantError(format!(
                "{where_}: transition side {name} has no matching clip on the track"
            )));
        };
        if clip.asset != *asset || static_effects(&clip.effects) != static_effects(effects) {
            return Err(InvariantError(format!(
                "{where_}: transition side {name} does not match clip #{}",
                clip.id
            )));
        }
        let rate = side_rate.expect("clip side has a rate");
        if clip.speed != rate {
            return Err(InvariantError(format!(
                "{where_}: transition side {name} rate does not match clip #{}",
                clip.id
            )));
        }
        let contiguous = match direction {
            Side::Outgoing => clip.asset_out == *src_in,
            Side::Incoming => clip.asset_in == *src_out,
        };
        if !contiguous {
            return Err(InvariantError(format!(
                "{where_}: transition side {name} is not contiguous with clip #{}",
                clip.id
            )));
        }
        Ok(())
    }
}

fn neighbour_index_in(segments: &[Segment], neighbour: Option<&Segment>) -> Option<usize> {
    let neighbour = neighbour?;
    segments
        .iter()
        .position(|segment| std::ptr::eq(segment, neighbour))
}

fn first_clip_before(segments: &[Segment], from: usize) -> Option<&crate::timeline::Clip> {
    for segment in segments[..from].iter().rev() {
        match segment {
            Segment::Gap(_) => continue,
            Segment::Clip(clip) => return Some(clip),
            Segment::Transition(_)
            | Segment::Text(_)
            | Segment::Adjustment(_)
            | Segment::Sequence(_) => return None,
        }
    }
    None
}

fn first_clip_after(segments: &[Segment], from: usize) -> Option<&crate::timeline::Clip> {
    for segment in segments.iter().skip(from + 1) {
        match segment {
            Segment::Gap(_) => continue,
            Segment::Clip(clip) => return Some(clip),
            Segment::Transition(_)
            | Segment::Text(_)
            | Segment::Adjustment(_)
            | Segment::Sequence(_) => return None,
        }
    }
    None
}
