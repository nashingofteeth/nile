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
use crate::timeline::{Segment, TransitionSource};

/// A violated model invariant, with the sequence/track/segment context.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct InvariantError(pub String);

impl Project {
    /// Check every structural and edit invariant in one place.
    pub fn invariants(&self) -> Result<(), InvariantError> {
        self.invariants_impl(true)
    }

    /// Edit-time invariants: the same checks minus the stored-playhead bound,
    /// because a shortening edit may leave the persisted cursor stale until
    /// the front-end writes its landing frame (`Document::save` clamps it).
    pub(crate) fn invariants_for_edit(&self) -> Result<(), InvariantError> {
        self.invariants_impl(false)
    }

    fn invariants_impl(&self, check_playhead: bool) -> Result<(), InvariantError> {
        self.validate()
            .map_err(|e| InvariantError(format!("validation: {e}")))?;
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
                        check_transition_side(
                            &where_,
                            "a",
                            &tr.a,
                            tr.dur,
                            si.checked_sub(1).and_then(|i| track.segments.get(i)),
                            Side::Outgoing,
                        )?;
                        check_transition_side(
                            &where_,
                            "b",
                            &tr.b,
                            tr.dur,
                            track.segments.get(si + 1),
                            Side::Incoming,
                        )?;
                    }
                }
            }
        }
        Ok(())
    }
}

enum Side {
    Outgoing,
    Incoming,
}

fn check_transition_side(
    where_: &str,
    name: &str,
    side: &TransitionSource,
    dur: Seconds,
    neighbour: Option<&Segment>,
    direction: Side,
) -> Result<(), InvariantError> {
    let side_rate = match side {
        TransitionSource::Clip { .. } => Some(side.checked_rate(dur).ok_or_else(|| {
            InvariantError(format!("{where_}: transition side {name} has no rate"))
        })?),
        TransitionSource::Black => None,
    };
    let Some(Segment::Clip(clip)) = neighbour else {
        return Ok(());
    };
    let TransitionSource::Clip {
        asset,
        src_in,
        src_out,
        ..
    } = side
    else {
        return Err(InvariantError(format!(
            "{where_}: transition side {name} is black beside clip #{}",
            clip.id
        )));
    };
    if clip.asset != *asset {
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
