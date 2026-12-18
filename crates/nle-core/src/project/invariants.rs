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
    segments: &'a [Segment],
}

fn check_transition(
    where_: &str,
    tr: &crate::timeline::Transition,
    si: usize,
    segments: &[Segment],
) -> Result<(), InvariantError> {
    SideCheck {
        where_,
        name: "a",
        side: &tr.a,
        dur: tr.dur,
        neighbour: si.checked_sub(1).and_then(|i| segments.get(i)),
        direction: Side::Outgoing,
        other_black: matches!(tr.b, TransitionSource::Black),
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
        let Some(clip) = neighbour_clip else {
            // Only a black-sided fade may consume a clip whole
            // (`transition_only_span`). A clip↔clip blend moved across a gap keeps
            // its side contiguous with its clip somewhere on the track; a hand-
            // edited side with no matching clip at all is still refused.
            if other_black {
                return Ok(());
            }
            let matched = segments.iter().any(|segment| match segment {
                Segment::Clip(candidate) => {
                    let contiguous = match direction {
                        Side::Outgoing => candidate.asset_out == *src_in,
                        Side::Incoming => candidate.asset_in == *src_out,
                    };
                    candidate.asset == *asset && contiguous && Some(candidate.speed) == side_rate
                }
                Segment::Gap(_) | Segment::Transition(_) | Segment::Text(_) => false,
            });
            if matched {
                return Ok(());
            }
            return Err(InvariantError(format!(
                "{where_}: transition side {name} has no matching clip on the track"
            )));
        };
        // Keyed effects are refused adjacent to blends by `sync_effect_sides`;
        // skip only that synthetic state, catch every stale static effect list.
        let keyed =
            clip.effects.iter().any(Effect::is_keyed) || effects.iter().any(Effect::is_keyed);
        if clip.asset != *asset || (!keyed && clip.effects != *effects) {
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
