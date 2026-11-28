//! The timeline: tracks of sequential segments — clips and gaps.
//!
//! A track is a *sequence*: segments play back-to-back, and a clip's
//! start is DERIVED (the sum of the durations before it). Overlaps are
//! unrepresentable; gaps — leading, interior, trailing — are ordinary
//! segments, not special state. Removing a segment IS a ripple; replacing
//! a clip with a gap IS "leave a gap".

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::time::{Seconds, checked_add, format_seconds};

/// Why a timeline operation or validation failed.
#[derive(Debug, Error)]
#[rustfmt::skip] pub enum TimelineError {
    /// The timeline has no video track.
    #[error("no video track in timeline")]
    NoVideoTrack,
    /// No clip with that id on any track.
    #[error("clip #{0} not found")]
    ClipNotFound(u32),
    /// No segment at that 0-based index in the track.
    #[error("no segment at index {0}")]
    SegmentNotFound(usize),
    /// The timeline's invariants are broken; the string says how.
    #[error("timeline corrupt: {0}")]
    Corrupt(String),
    /// A track exceeds [`MAX_TIMELINE_SECONDS`].
    #[error("a track is {len} s long — the timeline limit is {limit} s")]
    TooLong { /** The offending length. */ len: String, /** The limit, in seconds. */ limit: i64 },
}

mod crop;
mod effects;
mod model;

pub use crop::{CropPass, CropWindow, crop_passes};
#[cfg(test)]
use crop::{cap_crossings, keyed_passes};
pub(crate) use crop::clamp_crop_window;
pub use effects::{CROP_RUNGS, CropKey, Effect, EffectGeometry};
pub use model::{
    Clip, Gap, Segment, Transition, TransitionKind, TransitionSource, clip_position,
    offset_of_source, source_time,
};

/// The longest timeline we accept, in seconds — a day. Not a workflow
/// limit (nobody edits a day): it is the guard that keeps duration sums
/// (i64 rationals) from overflowing, which wraps a track's length
/// negative in release builds and panics in debug ones.
pub const MAX_TIMELINE_SECONDS: i64 = 24 * 60 * 60;

/// What a track carries: picture or sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackKind {
    /// Picture track; layers bottom→top at export.
    Video,
    /// Sound track; mixes into the programme audio.
    Audio,
}


/// One track: a kind, a mute flag, and a back-to-back sequence of segments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    /// Picture or sound.
    pub kind: TrackKind,
    /// A muted track contributes nothing to the mix. Defaults to `false` so
    /// a track written before this field existed still parses.
    #[serde(default)]
    pub muted: bool,
    /// The segments, in playback order.
    pub segments: Vec<Segment>,
}

impl Track {
    /// A new, empty track of `kind`.
    pub fn new(kind: TrackKind) -> Self {
        Self {
            kind,
            muted: false,
            segments: Vec::new(),
        }
    }

    /// Total duration: the sum of segment durations.
    pub fn end(&self) -> Seconds {
        self.segments
            .iter()
            .fold(Seconds::from_integer(0), |acc, s| acc + s.duration())
    }

    /// Start time of the segment at `index` (prefix sum of durations).
    pub fn start_of(&self, index: usize) -> Seconds {
        self.segments
            .iter()
            .take(index)
            .fold(Seconds::from_integer(0), |acc, s| acc + s.duration())
    }

    /// [`Track::end`] with checked arithmetic: `None` when a partial sum
    /// can't be represented. A validated track is always representable, but
    /// an edit's *intermediate* track can hold durations (a one-frame
    /// transition at an extreme fps) whose exact prefix sum exceeds
    /// `Ratio<i64>` even though the final total reduces. Refuse, never panic.
    pub(crate) fn checked_end(&self) -> Option<Seconds> {
        self.segments
            .iter()
            .try_fold(Seconds::from_integer(0), |acc, s| {
                checked_add(&acc, &s.checked_duration()?)
            })
    }

    /// [`Track::start_of`] with checked arithmetic.
    pub(crate) fn checked_start_of(&self, index: usize) -> Option<Seconds> {
        self.segments
            .iter()
            .take(index)
            .try_fold(Seconds::from_integer(0), |acc, s| {
                checked_add(&acc, &s.checked_duration()?)
            })
    }

    /// Index of the segment containing `t` (start ≤ t < end).
    pub fn index_at(&self, t: Seconds) -> Option<usize> {
        let mut acc = Seconds::from_integer(0);
        for (i, s) in self.segments.iter().enumerate() {
            let end = acc + s.duration();
            if acc <= t && t < end {
                return Some(i);
            }
            acc = end;
        }
        None
    }

    /// The clip segment containing `t`, if any.
    pub fn clip_at(&self, t: Seconds) -> Option<&Clip> {
        let i = self.index_at(t)?;
        match &self.segments[i] {
            Segment::Clip(c) => Some(c),
            Segment::Gap(_) | Segment::Transition(_) => None,
        }
    }

    /// Index of the clip segment with the given id.
    pub fn clip_index(&self, id: u32) -> Option<usize> {
        self.segments
            .iter()
            .position(|s| matches!(s, Segment::Clip(c) if c.id == id))
    }
}

/// A stack of tracks. Each track is an independent sequence; the timeline's
/// length is the longest one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Timeline {
    /// Tracks in stacking order (video layers bottom→top).
    pub tracks: Vec<Track>,
}

impl Default for Timeline {
    fn default() -> Self {
        Self::new()
    }
}

impl Timeline {
    /// A timeline with one empty video track.
    pub fn new() -> Self {
        Self {
            tracks: vec![Track::new(TrackKind::Video)],
        }
    }

    /// Slice the whole timeline to `[start, end)`. Clips are trimmed at the
    /// source level (speed included); gaps are shortened; a transition must
    /// be wholly inside the range. Every track is padded to the range length
    /// so an export of the slice has exactly `end - start` seconds.
    pub fn slice_range(&self, start: Seconds, end: Seconds) -> Result<Timeline, TimelineError> {
        if end <= start {
            return Err(TimelineError::Corrupt("empty slice range".into()));
        }
        let length = end - start;
        let mut tracks = Vec::with_capacity(self.tracks.len());
        for track in &self.tracks {
            let mut segments = Vec::new();
            let mut acc = Seconds::from_integer(0);
            for seg in &track.segments {
                let seg_end = acc + seg.duration();
                let take_start = if start > acc { start } else { acc };
                let take_end = if end < seg_end { end } else { seg_end };
                if take_start < take_end {
                    match seg {
                        Segment::Gap(_g) => segments.push(Segment::Gap(Gap {
                            duration: take_end - take_start,
                        })),
                        Segment::Clip(c) => {
                            let mut c = c.clone();
                            // Both ends are measured from the original start.
                            let in0 = c.asset_in;
                            c.asset_in = source_time(in0, c.speed, take_start - acc);
                            c.asset_out = source_time(in0, c.speed, take_end - acc);
                            if c.asset_out > c.asset_in {
                                segments.push(Segment::Clip(c));
                            }
                        }
                        Segment::Transition(tr) => {
                            if take_start != acc || take_end != seg_end {
                                return Err(TimelineError::Corrupt(
                                    "slice cuts through a transition".into(),
                                ));
                            }
                            segments.push(Segment::Transition(tr.clone()));
                        }
                    }
                }
                acc = seg_end;
            }
            let used: Seconds = segments.iter().map(Segment::duration).sum();
            if used < length {
                segments.push(Segment::Gap(Gap {
                    duration: length - used,
                }));
            }
            tracks.push(Track {
                kind: track.kind,
                muted: track.muted,
                segments,
            });
        }
        Ok(Timeline { tracks })
    }

    /// Track at `ti` (by position — the stacking order).
    pub fn track(&self, ti: usize) -> Option<&Track> {
        self.tracks.get(ti)
    }

    /// Track at `ti`, mutably.
    pub fn track_mut(&mut self, ti: usize) -> Option<&mut Track> {
        self.tracks.get_mut(ti)
    }

    /// All video tracks, in stacking order.
    pub fn video_tracks(&self) -> impl Iterator<Item = &Track> {
        self.tracks.iter().filter(|t| t.kind == TrackKind::Video)
    }

    /// All audio tracks, in stacking order.
    pub fn audio_tracks(&self) -> impl Iterator<Item = &Track> {
        self.tracks.iter().filter(|t| t.kind == TrackKind::Audio)
    }

    /// Append a track of `kind`; returns its index.
    pub fn add_track(&mut self, kind: TrackKind) -> usize {
        self.tracks.push(Track::new(kind));
        self.tracks.len() - 1
    }

    /// The first video track. Editing still assumes a single video track
    /// until the ops take an explicit index (M4 step 2).
    pub fn video_track(&self) -> Option<&Track> {
        self.video_tracks().next()
    }

    /// The first video track, mutably.
    pub fn video_track_mut(&mut self) -> Option<&mut Track> {
        self.tracks.iter_mut().find(|t| t.kind == TrackKind::Video)
    }

    /// End of the timeline (across all tracks).
    pub fn end(&self) -> Seconds {
        self.tracks
            .iter()
            .map(|t| t.end())
            .max()
            .unwrap_or_else(|| Seconds::from_integer(0))
    }

    /// Remove a clip by id, searching all tracks.
    pub fn remove_clip(&mut self, id: u32) -> Result<(), TimelineError> {
        for track in &mut self.tracks {
            if let Some(i) = track.clip_index(id) {
                track.segments.remove(i);
                return Ok(());
            }
        }
        Err(TimelineError::ClipNotFound(id))
    }

    /// Structural sanity: at least one video track, positive spans and
    /// gaps. Valid asset refs are the PROJECT's job (it owns the pool).
    /// Overlaps are unrepresentable.
    pub fn validate(&self) -> Result<(), TimelineError> {
        if self.video_tracks().next().is_none() {
            return Err(TimelineError::NoVideoTrack);
        }
        let limit = Seconds::from_integer(MAX_TIMELINE_SECONDS);
        for (ti, track) in self.tracks.iter().enumerate() {
            // Each segment's own invariants first: a zero `speed` must not
            // reach the length arithmetic below (it divides by it).
            for (si, seg) in track.segments.iter().enumerate() {
                let bad =
                    |what: &str| TimelineError::Corrupt(format!("track {ti} segment {si}: {what}"));
                match seg {
                    Segment::Clip(c) => {
                        if c.asset_out <= c.asset_in {
                            return Err(bad("clip has a non-positive source span"));
                        }
                        if c.speed <= Seconds::from_integer(0) {
                            return Err(bad("clip has a non-positive speed"));
                        }
                        if let Some(why) = c.effects.iter().find_map(Effect::validation_error) {
                            return Err(bad(why));
                        }
                    }
                    Segment::Gap(g) => {
                        if g.duration <= Seconds::from_integer(0) {
                            return Err(bad("gap has a non-positive duration"));
                        }
                    }
                    Segment::Transition(t) => {
                        if track.kind != TrackKind::Video {
                            return Err(bad("a transition is on an audio track"));
                        }
                        if t.dur <= Seconds::from_integer(0) {
                            return Err(bad("transition has a non-positive duration"));
                        }
                        if t.a.asset().is_none() && t.b.asset().is_none() {
                            return Err(bad("transition has no clip side"));
                        }
                        for side in [&t.a, &t.b] {
                            if let TransitionSource::Clip {
                                src_in,
                                src_out,
                                effects,
                                ..
                            } = side
                            {
                                if src_out <= src_in {
                                    return Err(bad(
                                        "transition side has a non-positive source span",
                                    ));
                                }
                                if let Some(why) = effects.iter().find_map(Effect::validation_error)
                                {
                                    return Err(bad(why));
                                }
                            }
                        }
                    }
                }
            }
            // Now the length. The durations and their sum are exact rationals,
            // so a hand-edited value that overflows either is corrupt — not
            // "long", and certainly not a panic.
            let mut end = Seconds::from_integer(0);
            for (si, seg) in track.segments.iter().enumerate() {
                let Some(d) = seg.checked_duration() else {
                    return Err(TimelineError::Corrupt(format!(
                        "track {ti} segment {si}: duration overflows"
                    )));
                };
                end = checked_add(&end, &d).ok_or_else(|| {
                    TimelineError::Corrupt(format!("track {ti}: length overflows"))
                })?;
            }
            if end > limit {
                // Not "corrupt": an edit simply asked for too much.
                return Err(TimelineError::TooLong {
                    len: format_seconds(&end),
                    limit: MAX_TIMELINE_SECONDS,
                });
            }
        }
        Ok(())
    }
}

/// Format helper re-exported for op descriptions.
#[allow(unused_imports)]
use format_seconds as _fmt_unused;

#[cfg(test)]
mod tests;
