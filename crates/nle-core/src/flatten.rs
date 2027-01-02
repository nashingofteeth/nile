//! Pure recursive flattening of nested-sequence references.
//!
//! Rendering needs a project-aware resolver that turns `Segment::Sequence`
//! windows into ordinary flat leaves before export compiles a graph. This
//! module is that pure model pass: it slices windows with exact checked
//! rationals, expands nested sequences recursively, assigns fresh flat segment
//! ids and records each leaf's real origin.
//!
//! Settings compatibility is strict: a nested child must have the same
//! `fps`, canvas (`video`), `fit`, audio-post settings, `audio_source` and
//! `export_preset` as the sequence that references it (including `None` vs
//! `Some` differences), otherwise [`flatten_sequence`] returns
//! [`FlattenError::SettingsMismatch`] instead of silently ignoring them.
//!
//! Track layout is deterministic:
//! - parent tracks keep their order;
//! - on a video track, the first child video track inlines into the parent
//!   slot; extra child video tracks and all child audio tracks are emitted
//!   immediately after that parent track, time-aligned with gaps outside the
//!   nested window up to the full root timeline end;
//! - on an audio track, the first child audio track inlines into the parent
//!   slot and extra child audio tracks are emitted the same way; child video
//!   tracks are ignored because an audio track is sound-only;
//! - extra child tracks whose window content is entirely gaps are omitted
//!   (never emitted as full-length all-gap tracks);
//! - a muted track contributes nothing: a muted child base track becomes a
//!   gap at the slot, muted extra child tracks are omitted, and a muted parent
//!   track replaces the nested slot with a gap and omits all extras (its own
//!   clips stay on the muted track).
//!
//! [`FlattenedTimeline::root_tracks`] records each original root track's
//! flattened base index, so root-addressed callers (such as `edl --track N`)
//! keep addressing the original track despite inserted child extra tracks.
//!
//! Transition adjacency is kept safe deterministically: if inlining a child
//! base would leave a transition with an invalid neighbour (for example a
//! child clip directly after a Black-sided blend, or a full-fade owner beside
//! a clip that breaks transition invariants), flattening refuses with
//! [`FlattenError::TransitionAdjacency`] instead of returning a timeline that
//! fails `Project::invariants`. This also covers an aligned window that keeps
//! a transition but excludes one of its matching neighbour clips (for example
//! `[0, 3)` over `clip [0,2) + transition [2,3) + clip [3,5)`): flatten refuses
//! typed rather than returning a transition without its neighbours.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::project::{Project, Sequence};
use crate::time::{Seconds, checked_add, checked_sub};
use crate::timeline::{
    Gap, NestedSequence, Segment, Timeline, TimelineError, Track, TrackKind, Transition,
    TransitionSource,
};

/// One nested window crossed from the root sequence to a leaf: the nested
/// segment id in its parent sequence and the effective child window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NestedStep {
    /// Nested segment id in the parent sequence.
    pub segment: u32,
    /// Child sequence the nested segment references.
    pub sequence: u32,
    /// Effective window start inside the child sequence after outer trims.
    #[serde(with = "crate::time::rational_ser")]
    pub sequence_in: Seconds,
    /// Effective window end inside the child sequence after outer trims.
    #[serde(with = "crate::time::rational_ser")]
    pub sequence_out: Seconds,
}

impl From<&NestedSequence> for NestedStep {
    fn from(nested: &NestedSequence) -> Self {
        Self {
            segment: nested.id,
            sequence: nested.sequence,
            sequence_in: nested.sequence_in,
            sequence_out: nested.sequence_out,
        }
    }
}

/// The original sequence and segment a flattened leaf came from, plus the
/// full root-to-leaf nesting chain (empty for a root-level leaf).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SegmentOrigin {
    /// Sequence id that owned the original leaf (the real leaf, not a nested
    /// wrapper sequence).
    pub sequence: u32,
    /// Original segment id inside `sequence`.
    pub segment: u32,
    /// Nested windows crossed from the flattened root to this leaf, in order.
    /// Empty for a leaf on the root timeline, keeping flat origins compact.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nested: Vec<NestedStep>,
}

/// A flat timeline plus the provenance of its id-bearing segments.
#[derive(Debug, Clone, PartialEq)]
pub struct FlattenedTimeline {
    /// The flattened timeline: no [`Segment::Sequence`] remains and every
    /// id-bearing segment has a fresh unique id in `1..n`.
    pub timeline: Timeline,
    /// Fresh flat segment id → original leaf identity. Contains clips,
    /// transitions, text and adjustment leaves (gaps carry no id); a
    /// transition side that consumed a clip whole also records that retired
    /// clip id under its remapped owner id.
    pub origins: BTreeMap<u32, SegmentOrigin>,
    /// Original root track index → flattened index of that track's inlined
    /// base track. Extra child tracks are emitted after their parent root
    /// base, so they shift later root indices but are not addressed by root
    /// track number (`root_tracks.len()` is the original root track count).
    pub root_tracks: Vec<usize>,
}

/// Why flattening a sequence failed.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum FlattenError {
    /// The requested sequence id is not in the project.
    #[error("sequence #{0} not found")]
    MissingSequence(u32),
    /// A nested segment references a sequence id not in the project.
    #[error(
        "sequence #{sequence}: nested segment #{segment} references missing sequence #{target}"
    )]
    MissingTarget {
        /// Sequence containing the nested segment.
        sequence: u32,
        /// Nested segment id in `sequence`.
        segment: u32,
        /// Missing target sequence id.
        target: u32,
    },
    /// A nested segment references its own sequence.
    #[error("sequence #{sequence}: nested segment #{segment} references itself")]
    SelfReference {
        /// Sequence containing the self-referencing segment.
        sequence: u32,
        /// The nested segment id.
        segment: u32,
    },
    /// A nested reference closes a cycle; `path` lists the sequence ids in
    /// order, ending with the repeated sequence.
    #[error("nested sequence cycle: {path:?}")]
    Cycle {
        /// The cycle path, from the first repeated sequence back to itself.
        path: Vec<u32>,
    },
    /// A window is negative, empty or overflows exact time arithmetic.
    #[error("invalid window {start}..{end} for sequence #{sequence}{}: {detail}", segment_suffix(*segment))]
    InvalidWindow {
        /// Sequence whose timeline the window addresses.
        sequence: u32,
        /// Nested segment id when this is a nested window; `None` for a root
        /// call window.
        segment: Option<u32>,
        /// Window start in seconds.
        start: Seconds,
        /// Window end in seconds.
        end: Seconds,
        /// Why the window is invalid.
        detail: &'static str,
    },
    /// A window extends past the referenced timeline's end.
    #[error("window {start}..{end} exceeds sequence #{sequence} length {length}{}", segment_suffix(*segment))]
    WindowOutOfBounds {
        /// Sequence whose timeline the window addresses.
        sequence: u32,
        /// Nested segment id when this is a nested window; `None` for a root
        /// call window.
        segment: Option<u32>,
        /// Window start in seconds.
        start: Seconds,
        /// Window end in seconds.
        end: Seconds,
        /// Referenced timeline length in seconds.
        length: Seconds,
    },
    /// A window boundary falls inside a transition instead of aligning with
    /// its edge.
    #[error("sequence #{sequence}: window {start}..{end} cuts through a transition")]
    TransitionCut {
        /// Sequence whose transition would be cut.
        sequence: u32,
        /// Window start in seconds.
        start: Seconds,
        /// Window end in seconds.
        end: Seconds,
    },
    /// A timeline slice failed for another reason; the string says why.
    #[error("sequence #{sequence}: slice failed: {detail}")]
    Slice {
        /// Sequence being sliced.
        sequence: u32,
        /// Underlying timeline failure detail.
        detail: String,
    },
    /// A nested child's output settings differ from its parent's.
    #[error("nested sequence #{sequence} setting `{field}` differs from its parent")]
    SettingsMismatch {
        /// Child sequence whose setting differs.
        sequence: u32,
        /// Setting field name.
        field: &'static str,
    },
    /// Flattening would leave a transition with an invalid neighbour.
    #[error("sequence #{sequence}: flattened transition adjacency invalid: {detail}")]
    TransitionAdjacency {
        /// Sequence whose track would violate transition adjacency.
        sequence: u32,
        /// Invariant detail naming the transition side.
        detail: String,
    },
    /// Exact rational arithmetic overflowed while aligning flattened content.
    #[error("sequence #{sequence}: {detail}")]
    Arithmetic {
        /// Sequence whose flatten arithmetic overflowed.
        sequence: u32,
        /// Static explanation of the failed arithmetic.
        detail: &'static str,
    },
    /// The flattened timeline ran out of fresh segment ids.
    #[error("flattened timeline exhausted segment ids")]
    IdExhausted,
}

/// Recursively resolve nested sequences for `sequence`, optionally for the
/// exact window `[start, end)`.
///
/// `window = None` flattens the full sequence. `Some((start, end))` validates
/// `start >= 0`, `end > start`, `end <= timeline end`, then uses
/// [`Timeline::slice_range`] so clips keep exact source timing (speed
/// included), text/adjustment spans are clipped and key origins shifted, and a
/// window cutting a transition is refused with [`FlattenError::TransitionCut`].
///
/// Missing/self/cyclic targets and invalid nested windows are rejected even if
/// the caller skipped `Project::validate`. Nested leaf provenance identifies
/// the actual leaf sequence and original segment id, not intermediate nested
/// wrappers. See the module documentation for track-layout, mute and settings
/// policies.
pub fn flatten_sequence(
    project: &Project,
    sequence: u32,
    window: Option<(Seconds, Seconds)>,
) -> Result<FlattenedTimeline, FlattenError> {
    let root = project
        .sequence(sequence)
        .ok_or(FlattenError::MissingSequence(sequence))?;
    validate_timeline_nested_windows(&root.timeline)?;
    let root_len = checked_timeline_end(&root.timeline, sequence)?;
    let (sliced, out_len) = match window {
        None => (None, root_len),
        Some((start, end)) => {
            validate_window(sequence, start, end, root_len)?;
            let length = checked_sub(&end, &start).ok_or(FlattenError::InvalidWindow {
                sequence,
                segment: None,
                start,
                end,
                detail: "window length overflows",
            })?;
            let sliced = slice_timeline(&root.timeline, sequence, start, end)?;
            (Some(sliced), length)
        }
    };
    let timeline = sliced.as_ref().unwrap_or(&root.timeline);
    let mut resolver = Resolver {
        project,
        origins: BTreeMap::new(),
        next_id: 1,
        chain: Vec::new(),
    };
    let mut stack = vec![sequence];
    let (tracks, root_tracks) = resolver.flatten_tracks(sequence, timeline, out_len, &mut stack)?;
    Ok(FlattenedTimeline {
        timeline: Timeline { tracks },
        origins: resolver.origins,
        root_tracks,
    })
}

struct Resolver<'a> {
    project: &'a Project,
    origins: BTreeMap<u32, SegmentOrigin>,
    next_id: u32,
    /// Active root-to-current nesting chain while flattening a nested child.
    chain: Vec<NestedStep>,
}

struct PreparedNested {
    sequence: u32,
    duration: Seconds,
    timeline: Timeline,
}

impl Resolver<'_> {
    fn alloc_id(&mut self) -> Result<u32, FlattenError> {
        if self.next_id == u32::MAX {
            return Err(FlattenError::IdExhausted);
        }
        let id = self.next_id;
        self.next_id = id + 1;
        Ok(id)
    }

    fn record_origin(&mut self, id: u32, sequence: u32, segment: u32) {
        self.origins.insert(
            id,
            SegmentOrigin {
                sequence,
                segment,
                nested: self.chain.clone(),
            },
        );
    }

    fn flatten_tracks(
        &mut self,
        sequence: u32,
        timeline: &Timeline,
        out_len: Seconds,
        stack: &mut Vec<u32>,
    ) -> Result<(Vec<Track>, Vec<usize>), FlattenError> {
        let mut output = Vec::new();
        let mut root_tracks = Vec::with_capacity(timeline.tracks.len());
        for track in &timeline.tracks {
            root_tracks.push(output.len());
            let (flat, extras) = self.flatten_track(sequence, track, out_len, stack)?;
            output.push(flat);
            output.extend(extras);
        }
        for (ti, track) in output.iter().enumerate() {
            crate::project::check_track_transitions(&track.segments).map_err(|error| {
                let message = error.to_string();
                let message = message.strip_prefix(": ").unwrap_or(&message);
                FlattenError::TransitionAdjacency {
                    sequence,
                    detail: format!("track {ti}: {message}"),
                }
            })?;
        }
        Ok((output, root_tracks))
    }

    fn flatten_track(
        &mut self,
        sequence: u32,
        track: &Track,
        out_len: Seconds,
        stack: &mut Vec<u32>,
    ) -> Result<(Track, Vec<Track>), FlattenError> {
        let mut inline = Vec::new();
        let mut extras = Vec::new();
        let mut offset = Seconds::from_integer(0);
        for segment in &track.segments {
            let dur = match segment {
                Segment::Gap(gap) => {
                    push_gap(&mut inline, gap.duration, sequence)?;
                    gap.duration
                }
                Segment::Sequence(nested) => {
                    if track.muted {
                        let window_dur = nested_window_duration(nested)?;
                        self.validate_nested_tree(sequence, nested, stack)?;
                        push_gap(&mut inline, window_dur, sequence)?;
                        window_dur
                    } else {
                        self.chain.push(NestedStep::from(nested));
                        let child = self.resolve_child(sequence, track.kind, nested, stack);
                        self.chain.pop();
                        let (child_tracks, window_dur) = child?;
                        let (base, extra_tracks) = split_child_tracks(child_tracks, track.kind);
                        match base {
                            Some(base) if !base.muted => inline.extend(base.segments),
                            _ => push_gap(&mut inline, window_dur, sequence)?,
                        }
                        for extra in extra_tracks {
                            if extra.muted || !has_non_gap(&extra.segments) {
                                continue;
                            }
                            extras.push(align_extra(extra, offset, window_dur, out_len, sequence)?);
                        }
                        window_dur
                    }
                }
                leaf => {
                    let dur = leaf.checked_duration().ok_or(FlattenError::Arithmetic {
                        sequence,
                        detail: "segment duration overflows",
                    })?;
                    inline.push(self.flatten_leaf(sequence, leaf)?);
                    dur
                }
            };
            offset = checked_add(&offset, &dur).ok_or(FlattenError::Arithmetic {
                sequence,
                detail: "track offset overflows",
            })?;
        }
        let flat = Track {
            kind: track.kind,
            muted: track.muted,
            sync: track.sync,
            segments: normalize_gaps(inline, sequence)?,
        };
        Ok((flat, extras))
    }

    fn flatten_leaf(&mut self, sequence: u32, segment: &Segment) -> Result<Segment, FlattenError> {
        match segment {
            Segment::Clip(source) => {
                let mut clip = source.clone();
                let id = self.alloc_id()?;
                self.record_origin(id, sequence, clip.id);
                clip.id = id;
                Ok(Segment::Clip(clip))
            }
            Segment::Text(source) => {
                let mut text = source.clone();
                let id = self.alloc_id()?;
                self.record_origin(id, sequence, text.id);
                text.id = id;
                Ok(Segment::Text(text))
            }
            Segment::Adjustment(source) => {
                let mut adjustment = source.clone();
                let id = self.alloc_id()?;
                self.record_origin(id, sequence, adjustment.id);
                adjustment.id = id;
                Ok(Segment::Adjustment(adjustment))
            }
            Segment::Transition(source) => {
                let mut transition = source.clone();
                let id = self.alloc_id()?;
                self.record_origin(id, sequence, transition.id);
                transition.id = id;
                self.remap_owner(sequence, &mut transition)?;
                Ok(Segment::Transition(transition))
            }
            Segment::Gap(_) | Segment::Sequence(_) => Err(FlattenError::Slice {
                sequence,
                detail: "unexpected segment in leaf flatten".to_string(),
            }),
        }
    }

    fn remap_owner(
        &mut self,
        sequence: u32,
        transition: &mut Transition,
    ) -> Result<(), FlattenError> {
        for side in [&mut transition.a, &mut transition.b] {
            let TransitionSource::Clip {
                owner: Some(owner), ..
            } = side
            else {
                continue;
            };
            let old = *owner;
            let fresh = self.alloc_id()?;
            self.record_origin(fresh, sequence, old);
            *owner = fresh;
        }
        Ok(())
    }

    fn validate_nested_tree(
        &self,
        sequence: u32,
        nested: &NestedSequence,
        stack: &mut Vec<u32>,
    ) -> Result<(), FlattenError> {
        let prepared = self.prepare_nested(sequence, nested, stack)?;
        stack.push(prepared.sequence);
        let result = prepared.timeline.tracks.iter().try_for_each(|track| {
            track.segments.iter().try_for_each(|segment| {
                if let Segment::Sequence(child) = segment {
                    self.validate_nested_tree(prepared.sequence, child, stack)?;
                }
                Ok(())
            })
        });
        stack.pop();
        result
    }

    fn resolve_child(
        &mut self,
        sequence: u32,
        parent_kind: TrackKind,
        nested: &NestedSequence,
        stack: &mut Vec<u32>,
    ) -> Result<(Vec<Track>, Seconds), FlattenError> {
        let prepared = self.prepare_nested(sequence, nested, stack)?;
        stack.push(prepared.sequence);
        let filtered =
            self.filter_child_timeline(prepared.sequence, prepared.timeline, parent_kind, stack);
        let result = match filtered {
            Ok(timeline) => self
                .flatten_tracks(prepared.sequence, &timeline, prepared.duration, stack)
                .map(|(tracks, _)| tracks),
            Err(error) => Err(error),
        };
        stack.pop();
        Ok((result?, prepared.duration))
    }

    fn filter_child_timeline(
        &self,
        sequence: u32,
        timeline: Timeline,
        parent_kind: TrackKind,
        stack: &mut Vec<u32>,
    ) -> Result<Timeline, FlattenError> {
        let base_index = timeline
            .tracks
            .iter()
            .position(|track| track.kind == parent_kind);
        let length = checked_timeline_end(&timeline, sequence)?;
        let mut tracks = Vec::new();
        for (index, track) in timeline.tracks.into_iter().enumerate() {
            if Some(index) == base_index {
                if track.muted {
                    self.validate_track_nested(sequence, &track, stack)?;
                    tracks.push(Track {
                        kind: track.kind,
                        muted: false,
                        sync: track.sync,
                        segments: vec![Segment::Gap(Gap { duration: length })],
                    });
                } else {
                    tracks.push(track);
                }
                continue;
            }
            let relevant = !track.muted
                && match parent_kind {
                    TrackKind::Video => true,
                    TrackKind::Audio => track.kind == TrackKind::Audio,
                };
            if relevant {
                tracks.push(track);
            } else {
                self.validate_track_nested(sequence, &track, stack)?;
            }
        }
        Ok(Timeline { tracks })
    }

    fn validate_track_nested(
        &self,
        sequence: u32,
        track: &Track,
        stack: &mut Vec<u32>,
    ) -> Result<(), FlattenError> {
        for segment in &track.segments {
            if let Segment::Sequence(nested) = segment {
                self.validate_nested_tree(sequence, nested, stack)?;
            }
        }
        Ok(())
    }

    fn prepare_nested(
        &self,
        sequence: u32,
        nested: &NestedSequence,
        stack: &[u32],
    ) -> Result<PreparedNested, FlattenError> {
        let target = self
            .project
            .sequence(nested.sequence)
            .ok_or(FlattenError::MissingTarget {
                sequence,
                segment: nested.id,
                target: nested.sequence,
            })?;
        if nested.sequence == sequence {
            return Err(FlattenError::SelfReference {
                sequence,
                segment: nested.id,
            });
        }
        if let Some(pos) = stack.iter().position(|id| *id == nested.sequence) {
            let mut path = stack[pos..].to_vec();
            path.push(nested.sequence);
            return Err(FlattenError::Cycle { path });
        }
        let parent = self
            .project
            .sequence(sequence)
            .ok_or(FlattenError::MissingSequence(sequence))?;
        check_settings(parent, target)?;
        let duration = nested_window_duration(nested)?;
        validate_timeline_nested_windows(&target.timeline)?;
        let target_len = checked_timeline_end(&target.timeline, target.id)?;
        if nested.sequence_out > target_len {
            return Err(FlattenError::WindowOutOfBounds {
                sequence: target.id,
                segment: Some(nested.id),
                start: nested.sequence_in,
                end: nested.sequence_out,
                length: target_len,
            });
        }
        let timeline = slice_timeline(
            &target.timeline,
            target.id,
            nested.sequence_in,
            nested.sequence_out,
        )?;
        Ok(PreparedNested {
            sequence: target.id,
            duration,
            timeline,
        })
    }
}

fn segment_suffix(segment: Option<u32>) -> String {
    match segment {
        Some(id) => format!(" segment #{id}"),
        None => String::new(),
    }
}

fn nested_window_duration(nested: &NestedSequence) -> Result<Seconds, FlattenError> {
    let duration = checked_sub(&nested.sequence_out, &nested.sequence_in).ok_or(
        FlattenError::InvalidWindow {
            sequence: nested.sequence,
            segment: Some(nested.id),
            start: nested.sequence_in,
            end: nested.sequence_out,
            detail: "nested window length overflows",
        },
    )?;
    let zero = Seconds::from_integer(0);
    if nested.sequence_in < zero || nested.sequence_out <= nested.sequence_in {
        return Err(FlattenError::InvalidWindow {
            sequence: nested.sequence,
            segment: Some(nested.id),
            start: nested.sequence_in,
            end: nested.sequence_out,
            detail: "nested window must be positive and non-negative",
        });
    }
    Ok(duration)
}

fn validate_timeline_nested_windows(timeline: &Timeline) -> Result<(), FlattenError> {
    for track in &timeline.tracks {
        for segment in &track.segments {
            if let Segment::Sequence(nested) = segment {
                nested_window_duration(nested)?;
            }
        }
    }
    Ok(())
}

fn has_non_gap(segments: &[Segment]) -> bool {
    segments
        .iter()
        .any(|segment| !matches!(segment, Segment::Gap(_)))
}

fn check_settings(parent: &Sequence, child: &Sequence) -> Result<(), FlattenError> {
    let mismatch = |field| FlattenError::SettingsMismatch {
        sequence: child.id,
        field,
    };
    if parent.fps != child.fps {
        return Err(mismatch("fps"));
    }
    if parent.video != child.video {
        return Err(mismatch("video"));
    }
    if parent.fit != child.fit {
        return Err(mismatch("fit"));
    }
    if parent.audio != child.audio {
        return Err(mismatch("audio"));
    }
    if parent.audio_source != child.audio_source {
        return Err(mismatch("audio_source"));
    }
    if parent.export_preset != child.export_preset {
        return Err(mismatch("export_preset"));
    }
    Ok(())
}

fn split_child_tracks(tracks: Vec<Track>, parent_kind: TrackKind) -> (Option<Track>, Vec<Track>) {
    let mut tracks = tracks;
    let base_index = tracks.iter().position(|track| track.kind == parent_kind);
    let base = base_index.map(|index| tracks.remove(index));
    let extras = match parent_kind {
        TrackKind::Video => tracks,
        TrackKind::Audio => tracks
            .into_iter()
            .filter(|track| track.kind == TrackKind::Audio)
            .collect(),
    };
    (base, extras)
}

fn align_extra(
    extra: Track,
    offset: Seconds,
    window_dur: Seconds,
    out_len: Seconds,
    sequence: u32,
) -> Result<Track, FlattenError> {
    let zero = Seconds::from_integer(0);
    let mut segments = Vec::new();
    if offset > zero {
        push_gap(&mut segments, offset, sequence)?;
    }
    segments.extend(extra.segments);
    let end = checked_add(&offset, &window_dur).ok_or(FlattenError::Arithmetic {
        sequence,
        detail: "extra track window end overflows",
    })?;
    if end > out_len {
        return Err(FlattenError::Arithmetic {
            sequence,
            detail: "extra track extends past the root timeline end",
        });
    }
    if end < out_len {
        let pad = checked_sub(&out_len, &end).ok_or(FlattenError::Arithmetic {
            sequence,
            detail: "extra track trailing gap overflows",
        })?;
        push_gap(&mut segments, pad, sequence)?;
    }
    Ok(Track {
        kind: extra.kind,
        muted: false,
        sync: extra.sync,
        segments: normalize_gaps(segments, sequence)?,
    })
}

fn push_gap(
    segments: &mut Vec<Segment>,
    duration: Seconds,
    sequence: u32,
) -> Result<(), FlattenError> {
    if duration <= Seconds::from_integer(0) {
        return Err(FlattenError::Arithmetic {
            sequence,
            detail: "gap duration must be positive",
        });
    }
    segments.push(Segment::Gap(Gap { duration }));
    Ok(())
}

fn normalize_gaps(segments: Vec<Segment>, sequence: u32) -> Result<Vec<Segment>, FlattenError> {
    let mut output: Vec<Segment> = Vec::with_capacity(segments.len());
    for segment in segments {
        match segment {
            Segment::Gap(gap) => {
                if gap.duration <= Seconds::from_integer(0) {
                    return Err(FlattenError::Arithmetic {
                        sequence,
                        detail: "gap duration must be positive",
                    });
                }
                if let Some(Segment::Gap(previous)) = output.last_mut() {
                    previous.duration = checked_add(&previous.duration, &gap.duration).ok_or(
                        FlattenError::Arithmetic {
                            sequence,
                            detail: "gap sum overflows",
                        },
                    )?;
                } else {
                    output.push(Segment::Gap(gap));
                }
            }
            other => output.push(other),
        }
    }
    Ok(output)
}

fn checked_timeline_end(timeline: &Timeline, sequence: u32) -> Result<Seconds, FlattenError> {
    let mut end = Seconds::from_integer(0);
    for track in &timeline.tracks {
        let len = track.checked_end().ok_or(FlattenError::Arithmetic {
            sequence,
            detail: "track length overflows",
        })?;
        if len > end {
            end = len;
        }
    }
    Ok(end)
}

fn validate_window(
    sequence: u32,
    start: Seconds,
    end: Seconds,
    length: Seconds,
) -> Result<(), FlattenError> {
    let zero = Seconds::from_integer(0);
    if start < zero || end <= start {
        return Err(FlattenError::InvalidWindow {
            sequence,
            segment: None,
            start,
            end,
            detail: if start < zero {
                "start is negative"
            } else {
                "end must be greater than start"
            },
        });
    }
    if end > length {
        return Err(FlattenError::WindowOutOfBounds {
            sequence,
            segment: None,
            start,
            end,
            length,
        });
    }
    Ok(())
}

fn slice_timeline(
    timeline: &Timeline,
    sequence: u32,
    start: Seconds,
    end: Seconds,
) -> Result<Timeline, FlattenError> {
    timeline
        .slice_range(start, end)
        .map_err(|error| match error {
            TimelineError::Corrupt(ref detail) if detail == "slice cuts through a transition" => {
                FlattenError::TransitionCut {
                    sequence,
                    start,
                    end,
                }
            }
            other => FlattenError::Slice {
                sequence,
                detail: other.to_string(),
            },
        })
}

#[cfg(test)]
mod tests;
