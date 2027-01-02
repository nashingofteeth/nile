//! The timeline data model: clips, gaps, segments and transitions, plus the
//! one timeline↔source time boundary.

use serde::{Deserialize, Serialize};

use super::{AdjustmentSegment, Effect, NestedSequence, Rgb, TextSegment, Track};
use crate::project::LinkId;
use crate::time::{Seconds, checked_add, checked_div, checked_mul, checked_sub, rational_ser};

/// One piece of media on a track. Its timeline position is derived from
/// the segments before it — a clip only owns its source range.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    /// Segment id, unique within the sequence.
    pub id: u32,
    /// Id of the pooled asset this clip reads.
    pub asset: u32,
    /// Source in-point in exact seconds.
    #[serde(with = "rational_ser")]
    pub asset_in: Seconds,
    /// Source out-point in exact seconds.
    #[serde(with = "rational_ser")]
    pub asset_out: Seconds,
    /// Playback rate relative to the source: timeline duration is
    /// `(asset_out - asset_in) / speed`. `1` is normal speed; a Kdenlive
    /// rate conform (e.g. 24 fps project over 29.97 fps media) is
    /// `project_rate / media_rate`. Never zero or negative.
    #[serde(with = "rational_ser")]
    pub speed: Seconds,
    /// Per-clip video effects, applied in order at export.
    #[serde(default)]
    pub effects: Vec<Effect>,
    /// Optional explicit link group shared with clips on other tracks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<LinkId>,
}

impl Clip {
    /// A normal-speed clip (`speed = 1`) with no effects.
    pub fn new(id: u32, asset: u32, asset_in: Seconds, asset_out: Seconds) -> Self {
        Self {
            id,
            asset,
            asset_in,
            asset_out,
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }
    }

    /// The source span the clip reads, before the speed factor.
    pub fn source_duration(&self) -> Seconds {
        self.asset_out - self.asset_in
    }

    /// The timeline span the clip occupies (source scaled by `speed`).
    /// Timeline duration, `(asset_out - asset_in) / speed`. Validated projects
    /// only: a zero/hostile speed panics here, so use `checked_duration`
    /// on a project that has not been through `validate` yet.
    pub fn duration(&self) -> Seconds {
        self.checked_duration()
            .expect("clip duration needs a validated non-zero speed")
    }

    /// [`Clip::duration`] with checked arithmetic: `None` when the source
    /// span or the division by `speed` exceeds the exact rational. A clip can
    /// be *validated* (its reduced duration fits) yet still make the raw
    /// subtraction overflow on a large common denominator — an extreme rate
    /// leaves asset bounds like `1 - 1/M`.
    pub(crate) fn checked_duration(&self) -> Option<Seconds> {
        checked_div(&checked_sub(&self.asset_out, &self.asset_in)?, &self.speed)
    }

    /// Source time at a timeline offset inside the clip (timeline →
    /// source). Edits move in timeline time but `asset_in/out` live in
    /// source time, so crossing that boundary scales by `speed`.
    pub fn source_at(&self, timeline_offset: Seconds) -> Seconds {
        source_time(self.asset_in, self.speed, timeline_offset)
    }

    /// Timeline offset of a source time inside the clip (source →
    /// timeline) — the inverse of [`Clip::source_at`].
    pub fn timeline_offset_of(&self, source: Seconds) -> Seconds {
        offset_of_source(self.asset_in, self.speed, source)
    }
}

/// Source time at a timeline offset, given a span's `asset_in` and `speed` —
/// the one definition of the timeline↔source boundary. A `Clip` calls this;
/// so does a recorded `FrameSource`, which has no `Clip` to ask.
pub fn source_time(asset_in: Seconds, speed: Seconds, timeline_offset: Seconds) -> Seconds {
    checked_source_time(asset_in, speed, timeline_offset)
        .expect("source time needs a validated non-zero speed")
}

/// A timeline delta expressed in source time (`timeline × speed`), checked.
/// Every call site that scales a clip or transition span crosses the
/// timeline↔source boundary through this one helper (adapters in `edit` and
/// `otio` share it) so a hostile rational refuses instead of panicking.
pub fn checked_source_span(timeline: Seconds, speed: Seconds) -> Option<Seconds> {
    checked_mul(&timeline, &speed)
}

/// [`source_time`] with checked arithmetic: `None` when the source span or
/// the offset scaled by `speed` is not representable. Readers of a hostile or
/// not-yet-validated project (a report, an OTIO span) use this.
pub fn checked_source_time(
    asset_in: Seconds,
    speed: Seconds,
    timeline_offset: Seconds,
) -> Option<Seconds> {
    checked_add(&asset_in, &checked_mul(&timeline_offset, &speed)?)
}

/// [`offset_of_source`] with checked arithmetic: `None` when the source
/// span or the division by `speed` is not representable.
pub fn checked_offset_of_source(
    asset_in: Seconds,
    speed: Seconds,
    source: Seconds,
) -> Option<Seconds> {
    let span = checked_sub(&source, &asset_in)?;
    checked_div(&span, &speed)
}

/// The inverse of [`source_time`]: a source time's offset from the span start.
pub fn offset_of_source(asset_in: Seconds, speed: Seconds, source: Seconds) -> Seconds {
    // Same validated-project contract as `Clip::duration`: say what failed
    // rather than panic inside `Ratio`.
    checked_offset_of_source(asset_in, speed, source)
        .expect("offset_of_source needs a validated representable source and non-zero speed")
}

/// The pooled asset and source span addressed by `clip`, across tracks. A
/// full-fade transition-only span answers for the clip id it consumed.
pub fn clip_source_span(tracks: &[Track], clip: u32) -> Option<(u32, Seconds, Seconds)> {
    for track in tracks {
        for segment in &track.segments {
            match segment {
                Segment::Clip(c) if c.id == clip => {
                    return Some((c.asset, c.asset_in, c.asset_out));
                }
                Segment::Transition(t) => {
                    for side in [&t.a, &t.b] {
                        if let TransitionSource::Clip {
                            asset,
                            src_in,
                            src_out,
                            owner: Some(owner),
                            ..
                        } = side
                            && *owner == clip
                        {
                            return Some((*asset, *src_in, *src_out));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    None
}

/// Absolute timeline position of `clip`'s `source` time, across tracks.
/// One helper so the annotation resolver and the model agree. A full-fade
/// transition-only span answers for the clip id it consumed.
pub fn clip_position(tracks: &[Track], clip: u32, source: Seconds) -> Option<Seconds> {
    for track in tracks {
        for (index, segment) in track.segments.iter().enumerate() {
            match segment {
                Segment::Clip(c) if c.id == clip => {
                    return checked_add(
                        &track.checked_start_of(index)?,
                        &checked_offset_of_source(c.asset_in, c.speed, source)?,
                    );
                }
                Segment::Transition(t) => {
                    for side in [&t.a, &t.b] {
                        let TransitionSource::Clip {
                            owner: Some(owner),
                            src_in,
                            ..
                        } = side
                        else {
                            continue;
                        };
                        if *owner != clip {
                            continue;
                        }
                        let speed = side.checked_rate(t.dur)?;
                        let offset = checked_offset_of_source(*src_in, speed, source)?;
                        return checked_add(&track.checked_start_of(index)?, &offset);
                    }
                }
                _ => {}
            }
        }
    }
    None
}

/// A stretch of nothing: black + silence. Leading, interior, and
/// trailing space are all just Gap segments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gap {
    /// Length of the gap in exact seconds.
    #[serde(with = "rational_ser")]
    pub duration: Seconds,
}

/// Where one side of a transition comes from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TransitionSource {
    /// A trimmed span of a pooled asset, in source seconds. Rendered into
    /// `dur` of timeline, so the side's rate is implied by the span.
    Clip {
        /// Id of the pooled asset.
        asset: u32,
        /// Source in-point in exact seconds.
        #[serde(with = "rational_ser")]
        src_in: Seconds,
        /// Source out-point in exact seconds.
        #[serde(with = "rational_ser")]
        src_out: Seconds,
        /// The neighbour's effects, copied when the side was built and kept in
        /// sync when the neighbour's list changes: the transition renders that
        /// neighbour's material, effects included.
        #[serde(default)]
        effects: Vec<Effect>,
        /// The id of the clip this side consumed whole, when a full-clip fade
        /// replaced the clip segment with the transition-only span. Ordinary
        /// blend sides carry `None` because their live neighbour still owns the
        /// id. The id stays retired in the sequence's segment space while the
        /// span lives, so id-addressed reads and edits reach this side.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        owner: Option<u32>,
    },
    /// Generated black — toward a gap or the timeline edge.
    Black,
}

impl TransitionSource {
    /// The pooled asset this side reads, if it is a clip side.
    pub fn asset(&self) -> Option<u32> {
        match self {
            TransitionSource::Clip { asset, .. } => Some(*asset),
            TransitionSource::Black => None,
        }
    }

    /// The consumed clip id this side owns, if it is a full-fade clip side.
    pub fn owner(&self) -> Option<u32> {
        match self {
            TransitionSource::Clip { owner, .. } => *owner,
            TransitionSource::Black => None,
        }
    }

    /// The clip side's source span, or `None` for black or an overflowing
    /// subtraction. Black needs no span; a clip side whose endpoints cannot
    /// be subtracted is a hostile hand-edited value that callers refuse or
    /// skip instead of panicking in `Ratio`'s operators.
    pub fn checked_span(&self) -> Option<Seconds> {
        match self {
            TransitionSource::Clip {
                src_in, src_out, ..
            } => checked_sub(src_out, src_in),
            TransitionSource::Black => None,
        }
    }

    /// The clip side's playback rate (`span / dur`), checked for overflow.
    /// Black has no rate; callers distinguish it with `is_black`-style
    /// matching when an absent rate must not hide a hostile clip side.
    pub fn checked_rate(&self, dur: Seconds) -> Option<Seconds> {
        checked_div(&self.checked_span()?, &dur)
    }
}

/// The transition shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransitionKind {
    /// `xfade=transition=fade` — blend the outgoing side into the incoming.
    Dissolve,
    /// `xfade=transition=fadeblack` — fade through black.
    FadeBlack,
    /// Fade out through a solid color, then in from it. The color lives in
    /// the variant because only a dip has one: there is no "dissolve with a
    /// color" state to represent.
    Dip {
        /// The dip color (typed sRGB; never a filter expression).
        color: Rgb,
    },
}

/// A transition between two source sides, occupying `dur` of timeline. It
/// *owns* both source spans (as a clip owns its own), so it never dangles
/// when neighbours change. A transition needs at least one clip side —
/// black↔black is meaningless.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    /// Segment id, unique within the sequence.
    pub id: u32,
    /// Blend length in exact seconds.
    #[serde(with = "rational_ser")]
    pub dur: Seconds,
    /// Visual blend kind.
    pub kind: TransitionKind,
    /// Outgoing (left) side.
    pub a: TransitionSource,
    /// Incoming (right) side.
    pub b: TransitionSource,
}

impl Transition {
    /// Whether this is a transition-only full-fade span: one clip side against
    /// black with no live adjacent clip on that side's outer edge, or a clip
    /// side carrying the consumed clip's `owner` id even when another clip now
    /// sits beside the faded span.
    pub fn is_transition_only(&self, prev: Option<&Segment>, next: Option<&Segment>) -> bool {
        match (&self.a, &self.b) {
            (TransitionSource::Clip { owner: Some(_), .. }, TransitionSource::Black)
            | (TransitionSource::Black, TransitionSource::Clip { owner: Some(_), .. }) => true,
            (TransitionSource::Clip { .. }, TransitionSource::Black) => {
                !matches!(prev, Some(Segment::Clip(_)))
            }
            (TransitionSource::Black, TransitionSource::Clip { .. }) => {
                !matches!(next, Some(Segment::Clip(_)))
            }
            _ => false,
        }
    }
}

/// One entry in a track's sequence: a clip, a gap, a blend, a text title, an
/// adjustment layer, or a nested sequence window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Segment {
    /// Playable media.
    Clip(Clip),
    /// Black + silence.
    Gap(Gap),
    /// A crossfade between its neighbours.
    Transition(Transition),
    /// Rendered text (video tracks only).
    Text(TextSegment),
    /// A transparent effect layer over the lower-track composite (video
    /// tracks only).
    Adjustment(AdjustmentSegment),
    /// A trim window into another sequence in the same project. Export,
    /// preview, proxies, stills/streams and audio masters resolve it through
    /// `flatten_sequence` (raw child leaves keep `edl://`; proxy-needed nested
    /// content renders flattened spans with typed flatten refusals).
    Sequence(NestedSequence),
}

impl Segment {
    /// The segment's timeline length in seconds.
    pub fn duration(&self) -> Seconds {
        match self {
            Segment::Clip(c) => c.duration(),
            Segment::Gap(g) => g.duration,
            Segment::Transition(t) => t.dur,
            Segment::Text(t) => t.duration,
            Segment::Adjustment(a) => a.duration,
            Segment::Sequence(n) => n.duration(),
        }
    }

    /// [`Segment::duration`], or `None` if the arithmetic would overflow.
    /// `validate` sums with this: a hand-edited project (a speed near zero, an
    /// extreme span) must be rejected, not panic the caller.
    pub(crate) fn checked_duration(&self) -> Option<Seconds> {
        match self {
            Segment::Clip(c) => c.checked_duration(),
            Segment::Gap(g) => Some(g.duration),
            Segment::Transition(t) => Some(t.dur),
            Segment::Text(t) => Some(t.duration),
            Segment::Adjustment(a) => Some(a.duration),
            Segment::Sequence(n) => n.checked_duration(),
        }
    }
}
