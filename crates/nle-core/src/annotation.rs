//! Notes, markers and expectations anchored to source media or the timeline.
//!
//! A source anchor is a media time, not a timeline position: trimming,
//! splitting or rippling the timeline cannot move it. A timeline anchor is
//! clip-relative (`clip` + `source`), so edits keep it on the same footage.

use serde::{Deserialize, Serialize};

use crate::edit::TimelineShift;
use crate::expect::Expectation;
use crate::provenance::Provenance;
use crate::time::{Seconds, checked_add, checked_sub, rational_ser};
use crate::timeline::{Segment, Track};

/// A note or marker attached to a project sequence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Annotation {
    /// Project-wide annotation id.
    pub id: u32,
    /// Sequence the annotation belongs to.
    pub sequence: u32,
    /// Note, marker or expectation payload.
    pub kind: AnnotationKind,
    /// Where the annotation points.
    pub anchor: Anchor,
    /// Who created it and when.
    pub provenance: Provenance,
    /// Open or resolved.
    #[serde(default)]
    pub status: AnnotationStatus,
}

impl Annotation {
    /// The note or chapter text, if this annotation carries one.
    pub fn text(&self) -> Option<&str> {
        match &self.kind {
            AnnotationKind::Note { text } => Some(text),
            AnnotationKind::Marker { text } => text.as_deref(),
            AnnotationKind::Expectation { .. } => None,
        }
    }

    /// A short label for notices and lists.
    pub fn label(&self) -> &'static str {
        match self.kind {
            AnnotationKind::Note { .. } => "note",
            AnnotationKind::Marker { .. } => "marker",
            AnnotationKind::Expectation { .. } => "expect",
        }
    }
}

/// What the annotation says. The payload lives in the variant, so a note
/// cannot exist without text and a marker carries at most a chapter title.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AnnotationKind {
    /// Free-form text at a point or range.
    Note {
        /// The note's text.
        text: String,
    },
    /// A point marker. It becomes a chapter when it carries a title; the
    /// optional text keeps existing nameless markers byte-identical.
    Marker {
        /// Chapter title, or `None` for a bare marker.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// A check a finished render must satisfy (see [`crate::expect`]).
    Expectation {
        /// The typed check.
        expect: Expectation,
    },
}

impl AnnotationKind {
    /// A point marker from raw user text: trimmed, with a blank title becoming
    /// a bare marker. The CLI, `:cmd` and the TUI all build through here so
    /// they cannot disagree on what "no title" means.
    pub fn marker(title: &str) -> Self {
        let title = title.trim();
        Self::Marker {
            text: (!title.is_empty()).then(|| title.to_string()),
        }
    }
}

/// Where the annotation points.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "on", rename_all = "snake_case")]
pub enum Anchor {
    /// A time inside one source file, or inside a logical recording's group
    /// clock. Both survive timeline edits.
    Source {
        /// Which media clock the time uses.
        source: SourceRef,
        /// The time on that clock, in exact seconds.
        #[serde(with = "rational_ser")]
        time: Seconds,
    },
    /// A point on the sequence timeline, not tied to a clip.
    ///
    /// This is the traditional editing marker: it survives clip deletion and
    /// can sit on a gap, and it follows the timeline span a length-changing
    /// edit inserts or removes (`reanchor_sequence`). A point marker is
    /// a frame reference; a range marker stays clip-relative [`Anchor::Timeline`]
    /// so its endpoints keep the footage.
    Sequence {
        /// Timeline time, in exact seconds.
        #[serde(with = "rational_ser")]
        time: Seconds,
    },
    /// A range on the timeline, held by the clips under its endpoints.
    /// Endpoints keep their **source** time, so a trim-in moves the note with
    /// the material instead of sliding it onto different footage. A note or
    /// marker is a point (`start == end`).
    Timeline {
        /// The range's start, anchored to a clip and its source time.
        start: ClipPoint,
        /// The range's end, anchored to a clip and its source time.
        end: ClipPoint,
    },
}

/// A timeline position tied to a clip and a media time inside it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ClipPoint {
    /// Clip id (unique within the sequence).
    pub clip: u32,
    /// Source time inside the clip, in exact seconds.
    #[serde(with = "rational_ser")]
    pub source: Seconds,
}

/// Which media clock a source anchor uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "of", rename_all = "snake_case")]
pub enum SourceRef {
    /// A single pooled asset.
    Asset {
        /// Id of the asset.
        id: u32,
    },
    /// A logical recording's group clock.
    Group {
        /// Id of the media group.
        id: u32,
    },
}

/// Resolution state for directives and expectations; notes can be resolved
/// too, so deleting is not the only way to clear a review list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationStatus {
    /// Still to be reviewed.
    #[default]
    Open,
    /// Reviewed and cleared.
    Resolved,
}

/// Shift sequence-level anchors by the edit's structural timeline span.
///
/// Insertion at `at` moves markers at `time >= at` right by `delta`. Removing
/// `[start, end)` leaves markers at or before `start` put, shifts markers at
/// `time >= end` left by the removed length (so `end` lands on `start`), and
/// drops a marker strictly inside the removed span with a warning. Other
/// anchors pass through untouched.
pub(crate) fn reanchor_sequence(
    annotations: &[Annotation],
    shift: TimelineShift,
) -> (Vec<Annotation>, Vec<String>) {
    let mut kept = Vec::with_capacity(annotations.len());
    let mut warnings = Vec::new();
    for annotation in annotations {
        let Anchor::Sequence { time } = &annotation.anchor else {
            kept.push(annotation.clone());
            continue;
        };
        let new_time = match shift {
            TimelineShift::Insert { at, delta } => {
                if *time < at {
                    *time
                } else {
                    match checked_add(time, &delta) {
                        Some(moved) => moved,
                        None => {
                            warnings.push(format!(
                                "dropped annotation #{}: its timeline marker would overflow",
                                annotation.id
                            ));
                            continue;
                        }
                    }
                }
            }
            TimelineShift::Remove { start, end } => {
                if *time <= start {
                    *time
                } else if *time < end {
                    warnings.push(format!(
                        "dropped annotation #{}: its timeline marker was inside the removed span",
                        annotation.id
                    ));
                    continue;
                } else {
                    match checked_sub(&end, &start).and_then(|removed| checked_sub(time, &removed))
                    {
                        Some(moved) => moved,
                        None => {
                            warnings.push(format!(
                                "dropped annotation #{}: its timeline marker would overflow",
                                annotation.id
                            ));
                            continue;
                        }
                    }
                }
            }
        };
        if new_time == *time {
            kept.push(annotation.clone());
        } else {
            let mut next = annotation.clone();
            next.anchor = Anchor::Sequence { time: new_time };
            kept.push(next);
        }
    }
    (kept, warnings)
}

/// Re-anchor timeline annotations after an edit. `before`/`after` are the
/// sequence's full track lists; source and sequence anchors pass through
/// untouched here (sequence markers follow the structural span in
/// [`reanchor_sequence`]).
///
/// A matching clip keeps its source point (trims, speed and ripples follow
/// the material); a split re-anchors to the one new clip with the same asset
/// and source; anything else is dropped with a warning. The caller records
/// both lists in the undo change, so a drop is undoable.
pub(crate) fn reanchor_timeline(
    annotations: &[Annotation],
    before: &[Track],
    after: &[Track],
) -> (Vec<Annotation>, Vec<String>) {
    let mut kept = Vec::with_capacity(annotations.len());
    let mut warnings = Vec::new();
    for annotation in annotations {
        let Anchor::Timeline { start, end } = &annotation.anchor else {
            kept.push(annotation.clone());
            continue;
        };
        let point = start == end;
        let start_new = resolve_point(start, before, after, false);
        let Some(start_new) = start_new else {
            warnings.push(format!(
                "dropped annotation #{}: its clip no longer has that source",
                annotation.id
            ));
            continue;
        };
        let end_new = if point {
            start_new
        } else {
            match resolve_point(end, before, after, true) {
                Some(end) => end,
                None => {
                    warnings.push(format!(
                        "dropped annotation #{}: its clip no longer has that source",
                        annotation.id
                    ));
                    continue;
                }
            }
        };
        let (Some(start_pos), Some(end_pos)) = (
            point_position(&start_new, after),
            point_position(&end_new, after),
        ) else {
            warnings.push(format!(
                "dropped annotation #{}: its clip no longer has that source",
                annotation.id
            ));
            continue;
        };
        if start_pos > end_pos {
            warnings.push(format!(
                "dropped annotation #{}: its timeline range collapsed",
                annotation.id
            ));
            continue;
        }
        let mut next = annotation.clone();
        next.anchor = Anchor::Timeline {
            start: start_new,
            end: end_new,
        };
        kept.push(next);
    }
    (kept, warnings)
}

#[derive(Clone, Copy)]
struct ClipSpan {
    id: u32,
    asset: u32,
    asset_in: Seconds,
    asset_out: Seconds,
    duration: Seconds,
}

fn resolve_point(
    point: &ClipPoint,
    before: &[Track],
    after: &[Track],
    closed: bool,
) -> Option<ClipPoint> {
    let (track_index, segment_index, old) = find_clip(before, point.clip)?;
    if point.source < old.asset_in || !inside(point.source, old.asset_in, old.asset_out, closed) {
        return None;
    }
    if let Some((_, _, new)) = find_clip(after, point.clip)
        && new.asset == old.asset
        && inside(point.source, new.asset_in, new.asset_out, closed)
    {
        return Some(ClipPoint {
            clip: new.id,
            source: point.source,
        });
    }

    // A split replaces one clip with two on the same track, inside the old
    // clip's timeline span and sharing one source boundary. Restricting the
    // fallback this far keeps a duplicate take elsewhere (another track, or
    // later on the same track) from silently stealing the note.
    let old_start = before[track_index].start_of(segment_index);
    let old_end = old_start + old.duration;
    let track = after.get(track_index)?;
    let mut candidates = track
        .segments
        .iter()
        .enumerate()
        .filter_map(|(index, segment)| match segment {
            Segment::Clip(clip)
                if clip.id != old.id
                    && clip.asset == old.asset
                    && inside(point.source, clip.asset_in, clip.asset_out, closed)
                    && (clip.asset_in == old.asset_in || clip.asset_out == old.asset_out) =>
            {
                let start = track.start_of(index);
                (start >= old_start && start + clip.duration() <= old_end).then_some(clip)
            }
            _ => None,
        });
    let first = candidates.next()?;
    if candidates.next().is_some() {
        return None;
    }
    Some(ClipPoint {
        clip: first.id,
        source: point.source,
    })
}

fn inside(source: Seconds, start: Seconds, end: Seconds, closed: bool) -> bool {
    source >= start && if closed { source <= end } else { source < end }
}

fn find_clip(tracks: &[Track], id: u32) -> Option<(usize, usize, ClipSpan)> {
    for (track_index, track) in tracks.iter().enumerate() {
        for (segment_index, segment) in track.segments.iter().enumerate() {
            match segment {
                Segment::Clip(clip) if clip.id == id => {
                    return Some((
                        track_index,
                        segment_index,
                        ClipSpan {
                            id: clip.id,
                            asset: clip.asset,
                            asset_in: clip.asset_in,
                            asset_out: clip.asset_out,
                            duration: clip.duration(),
                        },
                    ));
                }
                Segment::Transition(t) => {
                    for side in [&t.a, &t.b] {
                        if let crate::timeline::TransitionSource::Clip {
                            asset,
                            src_in,
                            src_out,
                            owner: Some(owner),
                            ..
                        } = side
                            && *owner == id
                        {
                            return Some((
                                track_index,
                                segment_index,
                                ClipSpan {
                                    id: *owner,
                                    asset: *asset,
                                    asset_in: *src_in,
                                    asset_out: *src_out,
                                    duration: t.dur,
                                },
                            ));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    None
}

fn point_position(point: &ClipPoint, tracks: &[Track]) -> Option<Seconds> {
    crate::timeline::clip_position(tracks, point.clip, point.source)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provenance::{Actor, Provenance};
    use crate::timeline::{Clip, TrackKind};

    fn s(n: i64) -> Seconds {
        Seconds::from_integer(n)
    }

    fn clip(id: u32, asset: u32, asset_in: i64, asset_out: i64) -> Segment {
        Segment::Clip(Clip::new(id, asset, s(asset_in), s(asset_out)))
    }

    fn track(segments: Vec<Segment>) -> Track {
        Track {
            kind: TrackKind::Video,
            muted: false,
            sync: true,
            segments,
        }
    }

    fn note(id: u32, start: (u32, i64), end: (u32, i64)) -> Annotation {
        Annotation {
            id,
            sequence: 1,
            kind: AnnotationKind::Note {
                text: format!("note {id}"),
            },
            anchor: Anchor::Timeline {
                start: ClipPoint {
                    clip: start.0,
                    source: s(start.1),
                },
                end: ClipPoint {
                    clip: end.0,
                    source: s(end.1),
                },
            },
            provenance: Provenance {
                actor: Actor::Human,
                at: 0,
            },
            status: AnnotationStatus::Open,
        }
    }

    #[test]
    fn a_timeline_point_follows_its_material_and_a_source_point_ignores_edits() {
        let before = vec![track(vec![clip(1, 1, 0, 4)])];
        // The clip heads at 0 with asset_in 0, so source 2 is timeline 2.
        let source = Annotation {
            id: 9,
            sequence: 1,
            kind: AnnotationKind::Marker { text: None },
            anchor: Anchor::Source {
                source: SourceRef::Asset { id: 1 },
                time: s(2),
            },
            provenance: Provenance {
                actor: Actor::Human,
                at: 0,
            },
            status: AnnotationStatus::Open,
        };
        // A ripple moves the clip to 3..7; the point moves with it.
        let after = vec![track(vec![
            Segment::Gap(crate::timeline::Gap { duration: s(3) }),
            clip(1, 1, 0, 4),
        ])];
        let (kept, warnings) =
            reanchor_timeline(&[note(1, (1, 2), (1, 2)), source], &before, &after);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(kept.len(), 2);
        assert_eq!(
            kept[0].anchor,
            Anchor::Timeline {
                start: ClipPoint {
                    clip: 1,
                    source: s(2)
                },
                end: ClipPoint {
                    clip: 1,
                    source: s(2)
                }
            }
        );
        assert!(matches!(kept[1].anchor, Anchor::Source { .. }));
    }

    #[test]
    fn a_range_follows_a_ripple_and_splits_across_a_cut() {
        let before = vec![track(vec![clip(1, 1, 0, 10)])];
        let range = note(1, (1, 2), (1, 8));

        let after = vec![track(vec![
            Segment::Gap(crate::timeline::Gap { duration: s(3) }),
            clip(1, 1, 0, 10),
        ])];
        let (kept, warnings) = reanchor_timeline(std::slice::from_ref(&range), &before, &after);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(
            kept[0].anchor, range.anchor,
            "both endpoints follow the clip"
        );

        let split = vec![track(vec![clip(1, 1, 0, 5), clip(2, 1, 5, 10)])];
        let (kept, warnings) = reanchor_timeline(&[range], &before, &split);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(matches!(
            kept[0].anchor,
            Anchor::Timeline {
                start: ClipPoint { clip: 1, .. },
                end: ClipPoint { clip: 2, .. }
            }
        ));
    }

    #[test]
    fn a_range_with_one_endpoint_gone_is_dropped() {
        let before = vec![track(vec![clip(1, 1, 0, 10)])];
        // A trim consumes the tail, including the range's end.
        let after = vec![track(vec![clip(1, 1, 0, 6)])];
        let (kept, warnings) = reanchor_timeline(&[note(1, (1, 2), (1, 8))], &before, &after);
        assert!(kept.is_empty());
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn a_split_reanchors_to_the_piece_that_holds_the_source() {
        let before = vec![track(vec![clip(1, 1, 0, 10)])];
        // Split at source 5: left keeps id 1, right is id 2.
        let after = vec![track(vec![clip(1, 1, 0, 5), clip(2, 1, 5, 10)])];
        let (kept, warnings) = reanchor_timeline(&[note(1, (1, 7), (1, 7))], &before, &after);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(kept.len(), 1);
        assert!(matches!(
            kept[0].anchor,
            Anchor::Timeline {
                start: ClipPoint { clip: 2, .. },
                ..
            }
        ));
    }

    #[test]
    fn a_removed_clip_drops_its_note_with_a_warning() {
        let before = vec![track(vec![clip(1, 1, 0, 4)])];
        let after = vec![track(Vec::new())];
        let (kept, warnings) = reanchor_timeline(&[note(1, (1, 1), (1, 2))], &before, &after);
        assert!(kept.is_empty());
        assert_eq!(warnings.len(), 1);
        assert!(
            warnings[0].contains("dropped annotation #1"),
            "{warnings:?}"
        );
    }

    #[test]
    fn a_trimmed_away_point_is_dropped() {
        let before = vec![track(vec![clip(1, 1, 0, 10)])];
        // Trim the head to source 3: source 1 is gone.
        let after = vec![track(vec![clip(1, 1, 3, 10)])];
        let (kept, warnings) = reanchor_timeline(&[note(1, (1, 1), (1, 1))], &before, &after);
        assert!(kept.is_empty());
        assert!(
            warnings[0].contains("dropped annotation #1"),
            "{warnings:?}"
        );
    }

    #[test]
    fn a_duplicate_take_on_another_track_does_not_steal_a_note() {
        let before = vec![
            track(vec![clip(1, 1, 0, 10)]),
            track(vec![clip(2, 1, 0, 10)]),
        ];
        // The owning clip is gone; the same footage on another track is not
        // its split sibling.
        let after = vec![track(Vec::new()), track(vec![clip(2, 1, 0, 10)])];
        let (kept, warnings) = reanchor_timeline(&[note(1, (1, 5), (1, 5))], &before, &after);
        assert!(kept.is_empty(), "the note did not teleport to track 2");
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn a_copy_outside_the_old_span_does_not_steal_a_note() {
        let before = vec![track(vec![clip(1, 1, 0, 10), clip(3, 1, 0, 10)])];
        // Deleting clip #1 leaves a gap; the later copy starts after the old
        // span, so it is not a split sibling.
        let after = vec![track(vec![
            Segment::Gap(crate::timeline::Gap { duration: s(10) }),
            clip(3, 1, 0, 10),
        ])];
        let (kept, warnings) = reanchor_timeline(&[note(1, (1, 5), (1, 5))], &before, &after);
        assert!(kept.is_empty(), "the note did not move to the later copy");
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn a_point_on_the_tail_is_dropped_by_a_trim() {
        let before = vec![track(vec![clip(1, 1, 0, 10)])];
        // Trim the tail to source 8: source 9 is gone, so the point is too.
        let after = vec![track(vec![clip(1, 1, 0, 8)])];
        let (kept, warnings) = reanchor_timeline(&[note(1, (1, 9), (1, 9))], &before, &after);
        assert!(kept.is_empty());
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn an_ambiguous_reused_asset_is_dropped() {
        let before = vec![track(vec![clip(1, 1, 0, 20)])];
        // Two new pieces inside the old span both read that source; neither
        // is evidence for which one owns the note.
        let after = vec![track(vec![clip(2, 1, 0, 10), clip(3, 1, 0, 10)])];
        let (kept, warnings) = reanchor_timeline(&[note(1, (1, 5), (1, 5))], &before, &after);
        assert!(kept.is_empty(), "two candidates are not evidence");
        assert_eq!(warnings.len(), 1);
    }
}
