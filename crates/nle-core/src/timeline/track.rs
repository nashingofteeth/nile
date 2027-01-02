//! Tracks and the timeline: the ordered segment sequences and their
//! structural validation.

use serde::{Deserialize, Serialize};

use super::{
    Clip, Effect, Gap, MAX_TIMELINE_SECONDS, Segment, TimelineError, TransitionSource,
    checked_source_time,
};
use crate::time::{Seconds, checked_add, checked_sub, format_seconds};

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
    /// Whether a length change on the base video track ripples this track.
    /// Defaults to `true`; the first video track is clamped to it (the
    /// master sequence) and cannot opt out.
    #[serde(default = "sync_default")]
    pub sync: bool,
    /// The segments, in playback order.
    pub segments: Vec<Segment>,
}

impl Track {
    /// A new, empty track of `kind`.
    pub fn new(kind: TrackKind) -> Self {
        Self {
            kind,
            muted: false,
            sync: true,
            segments: Vec::new(),
        }
    }

    /// A track of `kind` with `segments` (the common load path; sync on).
    pub fn with_segments(kind: TrackKind, segments: Vec<Segment>) -> Self {
        Self {
            kind,
            muted: false,
            sync: true,
            segments,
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

    /// Start time of the segment at `index`, with checked arithmetic.
    pub(crate) fn checked_start_of(&self, index: usize) -> Option<Seconds> {
        self.segments
            .iter()
            .take(index)
            .try_fold(Seconds::from_integer(0), |acc, s| {
                checked_add(&acc, &s.checked_duration()?)
            })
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
            Segment::Gap(_)
            | Segment::Transition(_)
            | Segment::Text(_)
            | Segment::Adjustment(_)
            | Segment::Sequence(_) => None,
        }
    }

    /// Index of the clip segment with the given id.
    pub fn clip_index(&self, id: u32) -> Option<usize> {
        self.segments
            .iter()
            .position(|s| matches!(s, Segment::Clip(c) if c.id == id))
    }

    /// Index of the clip, text, adjustment or nested-sequence segment with
    /// the given id — the id set `--clip N` addresses (transitions share the
    /// id space but are not clip-targeted by id).
    pub fn clip_or_text_index(&self, id: u32) -> Option<usize> {
        self.segments.iter().position(|s| match s {
            Segment::Clip(c) => c.id == id,
            Segment::Text(t) => t.id == id,
            Segment::Adjustment(a) => a.id == id,
            Segment::Sequence(n) => n.id == id,
            Segment::Gap(_) | Segment::Transition(_) => false,
        })
    }

    /// Index of the transition-only span whose `TransitionSource::Clip` side
    /// consumed `id` whole, if any. This is how id-addressed effects keep
    /// reaching a clip after a full fade replaced its segment.
    pub fn clip_owner_index(&self, id: u32) -> Option<usize> {
        self.segments.iter().position(|s| match s {
            Segment::Transition(t) => t.a.owner() == Some(id) || t.b.owner() == Some(id),
            _ => false,
        })
    }

    /// Index of a clip/text id or a full-fade span owned by that id.
    pub fn clip_addressed_index(&self, id: u32) -> Option<usize> {
        self.clip_or_text_index(id)
            .or_else(|| self.clip_owner_index(id))
    }

    /// Index of any id-bearing segment (clip, transition, text, or
    /// adjustment) with the given id — the id space is shared per sequence.
    pub fn segment_id_index(&self, id: u32) -> Option<usize> {
        self.segments.iter().position(|s| match s {
            Segment::Clip(c) => c.id == id,
            Segment::Transition(t) => t.id == id,
            Segment::Text(t) => t.id == id,
            Segment::Adjustment(a) => a.id == id,
            Segment::Sequence(n) => n.id == id,
            Segment::Gap(_) => false,
        })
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
    /// source level (speed included) and keyed clip effects rebase their
    /// authored origins when the clip head is cut, exactly like a trim-in;
    /// gaps are shortened; a transition must be wholly inside the range.
    /// Every track is padded to the range length so an export of the slice
    /// has exactly `end - start` seconds.
    pub fn slice_range(&self, start: Seconds, end: Seconds) -> Result<Timeline, TimelineError> {
        let corrupt = |what: &str| TimelineError::Corrupt(what.to_string());
        if end <= start {
            return Err(corrupt("empty slice range"));
        }
        let length = checked_sub(&end, &start).ok_or_else(|| corrupt("slice range overflows"))?;
        let mut tracks = Vec::with_capacity(self.tracks.len());
        for track in &self.tracks {
            let mut segments = Vec::new();
            let mut acc = Seconds::from_integer(0);
            for seg in &track.segments {
                let seg_dur = seg
                    .checked_duration()
                    .ok_or_else(|| corrupt("slice segment duration overflows"))?;
                let seg_end = checked_add(&acc, &seg_dur)
                    .ok_or_else(|| corrupt("slice segment boundary overflows"))?;
                let take_start = if start > acc { start } else { acc };
                let take_end = if end < seg_end { end } else { seg_end };
                if take_start < take_end {
                    let take = checked_sub(&take_end, &take_start)
                        .ok_or_else(|| corrupt("slice segment span overflows"))?;
                    match seg {
                        Segment::Gap(_g) => segments.push(Segment::Gap(Gap { duration: take })),
                        Segment::Clip(c) => {
                            let mut c = c.clone();
                            // Both ends are measured from the original start.
                            let in0 = c.asset_in;
                            let offset_in = checked_sub(&take_start, &acc)
                                .ok_or_else(|| corrupt("slice clip offset overflows"))?;
                            let offset_out = checked_sub(&take_end, &acc)
                                .ok_or_else(|| corrupt("slice clip offset overflows"))?;
                            c.asset_in = checked_source_time(in0, c.speed, offset_in)
                                .ok_or_else(|| corrupt("slice source time overflows"))?;
                            c.asset_out = checked_source_time(in0, c.speed, offset_out)
                                .ok_or_else(|| corrupt("slice source time overflows"))?;
                            if c.asset_out > c.asset_in {
                                c.rebase_crop_keys(offset_in)
                                    .map_err(|e| corrupt(&e.to_string()))?;
                                segments.push(Segment::Clip(c));
                            }
                        }
                        Segment::Transition(tr) => {
                            if take_start != acc || take_end != seg_end {
                                return Err(corrupt("slice cuts through a transition"));
                            }
                            segments.push(Segment::Transition(tr.clone()));
                        }
                        Segment::Text(t) => {
                            let mut t = t.clone();
                            t.duration = take;
                            segments.push(Segment::Text(t));
                        }
                        Segment::Adjustment(a) => {
                            let mut a = a.clone();
                            let offset = checked_sub(&take_start, &acc)
                                .ok_or_else(|| corrupt("slice adjustment offset overflows"))?;
                            a.duration = take;
                            a.shift_key_origins(offset)
                                .map_err(|e| TimelineError::Corrupt(e.to_string()))?;
                            segments.push(Segment::Adjustment(a));
                        }
                        Segment::Sequence(n) => {
                            let offset = checked_sub(&take_start, &acc)
                                .ok_or_else(|| corrupt("slice nested offset overflows"))?;
                            let piece = n
                                .trimmed(offset, take)
                                .map_err(|e| TimelineError::Corrupt(e.to_string()))?;
                            segments.push(Segment::Sequence(piece));
                        }
                    }
                }
                acc = seg_end;
            }
            let mut used = Seconds::from_integer(0);
            for seg in &segments {
                let dur = seg
                    .checked_duration()
                    .ok_or_else(|| corrupt("slice segment duration overflows"))?;
                used = checked_add(&used, &dur)
                    .ok_or_else(|| corrupt("slice track length overflows"))?;
            }
            if used < length {
                let pad = checked_sub(&length, &used)
                    .ok_or_else(|| corrupt("slice padding overflows"))?;
                segments.push(Segment::Gap(Gap { duration: pad }));
            }
            tracks.push(Track {
                kind: track.kind,
                muted: track.muted,
                sync: track.sync,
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

    /// The first video track (the master; explicit-track edits use the `_on`
    /// APIs).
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
                        if let Some(kind) = duplicate_effect_kind(&c.effects) {
                            return Err(bad(&format!("duplicate {kind} effect")));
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
                    Segment::Text(t) => {
                        if track.kind != TrackKind::Video {
                            return Err(bad("a text is on an audio track"));
                        }
                        if let Some(why) = t.validation_error() {
                            return Err(bad(&why));
                        }
                    }
                    Segment::Adjustment(a) => {
                        if track.kind != TrackKind::Video {
                            return Err(bad("an adjustment layer is on an audio track"));
                        }
                        if let Some(kind) = duplicate_effect_kind(&a.effects) {
                            return Err(bad(&format!("duplicate {kind} effect")));
                        }
                        if let Some(why) = a.validation_error() {
                            return Err(bad(&why));
                        }
                    }
                    Segment::Sequence(n) => {
                        if let Some(why) = n.validation_error() {
                            return Err(bad(&why));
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
                                if let Some(kind) = duplicate_effect_kind(effects) {
                                    return Err(bad(&format!("duplicate {kind} effect")));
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

fn duplicate_effect_kind(effects: &[Effect]) -> Option<&'static str> {
    effects.iter().enumerate().find_map(|(i, effect)| {
        effects[..i]
            .iter()
            .any(|previous| previous.kind() == effect.kind())
            .then(|| effect.kind())
    })
}

/// `sync` defaults to true for a track written before the field existed.
fn sync_default() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_defaults_true_and_round_trips_false() {
        let mut value = serde_json::to_value(Track::new(TrackKind::Video)).expect("track");
        assert_eq!(value["sync"], true);
        value.as_object_mut().expect("object").remove("sync");
        let parsed: Track = serde_json::from_value(value).expect("old track");
        assert!(parsed.sync, "a missing sync means true");

        let mut off = Track::new(TrackKind::Audio);
        off.sync = false;
        let text = serde_json::to_string(&off).expect("serialize");
        let back: Track = serde_json::from_str(&text).expect("deserialize");
        assert!(!back.sync);
    }
}
