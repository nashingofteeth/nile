//! Text-based editing over a stored transcript.
//!
//! Transcript words live in asset source seconds. A selection of words becomes
//! a source interval, and a track's [`TimeMap`] for that asset turns the
//! overlapping source pieces into half-open timeline ranges — the same exact
//! seconds the playhead and range edits use. The plan then emits ordinary
//! [`Action::ReplaceRange`] actions with no replacement segments, ordered from
//! the end of the timeline backwards so one undo batch cannot shift the
//! coordinates of a range it has not removed yet.

use thiserror::Error;

use crate::action::Action;
use crate::analysis::Transcript;
use crate::project::Project;
use crate::time::{Seconds, secs_f64};
use crate::timemap::{TimeMap, TimeMapError};

/// Why a transcript selection could not be mapped or planned.
#[derive(Debug, Error, PartialEq)]
pub enum TranscriptEditError {
    /// The transcript holds no words to select.
    #[error("the transcript has no words")]
    EmptyTranscript,
    /// The selection's inclusive end is before its start.
    #[error("word selection starts at {first} after it ends at {last}")]
    ReversedSelection {
        /// Inclusive first word index.
        first: usize,
        /// Inclusive last word index.
        last: usize,
    },
    /// A selected word index is not in the transcript.
    #[error("word {index} is out of range for a transcript with {count} word(s)")]
    WordOutOfRange {
        /// The 0-based word index that was addressed.
        index: usize,
        /// How many words the transcript has.
        count: usize,
    },
    /// The addressed track does not exist on the active sequence.
    #[error("no track {track} on this sequence")]
    TrackNotFound {
        /// The 0-based track index that was addressed.
        track: usize,
    },
    /// None of the selected source span is shown by the asset's clips on the
    /// target track.
    #[error("selected words map to no timeline range on track {track} for asset #{asset}")]
    NoTimelineRange {
        /// The 0-based target track.
        track: usize,
        /// The transcript's asset id.
        asset: u32,
    },
    /// Exact time-map arithmetic overflowed.
    #[error(transparent)]
    TimeMap(#[from] TimeMapError),
}

impl TranscriptEditError {
    /// User-facing text with 1-based track and word labels. Core errors keep
    /// 0-based model indices; the CLI and TUI both translate through this one
    /// method so their refusals cannot drift.
    pub fn user_message(&self) -> String {
        match self {
            Self::ReversedSelection { first, last } => format!(
                "word selection starts at {} after it ends at {}",
                first + 1,
                last + 1
            ),
            Self::WordOutOfRange { index, count } => format!(
                "word {} is out of range for a transcript with {count} word(s)",
                index + 1
            ),
            Self::TrackNotFound { track } => format!("no track #{}", track + 1),
            Self::NoTimelineRange { track, asset } => format!(
                "selected words map to no timeline range on track {} for asset #{asset}",
                track + 1
            ),
            other => other.to_string(),
        }
    }
}

/// An inclusive, 0-based word selection (the CLI prints 1-based labels).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WordSelection {
    first: usize,
    last: usize,
}

impl WordSelection {
    /// Build an inclusive selection; a reversed range is refused.
    pub fn new(first: usize, last: usize) -> Result<Self, TranscriptEditError> {
        if first > last {
            return Err(TranscriptEditError::ReversedSelection { first, last });
        }
        Ok(Self { first, last })
    }

    /// Select one word.
    pub fn word(index: usize) -> Self {
        Self {
            first: index,
            last: index,
        }
    }

    /// The inclusive first word index.
    pub fn first(self) -> usize {
        self.first
    }

    /// The inclusive last word index.
    pub fn last(self) -> usize {
        self.last
    }
}

/// Which side of the text selection an edit keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranscriptEditMode {
    /// Remove the selected words' mapped timeline ranges.
    Cut,
    /// Keep the selected words; remove the unselected prefix/suffix ranges.
    Keep,
}

impl TranscriptEditMode {
    /// The command word (`cut` or `keep`).
    pub fn label(self) -> &'static str {
        match self {
            Self::Cut => "cut",
            Self::Keep => "keep",
        }
    }
}

/// One half-open timeline range mapped from a source selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MappedRange {
    /// 0-based track index the range lives on.
    pub track: usize,
    /// Timeline start (inclusive).
    pub start: Seconds,
    /// Timeline end (exclusive).
    pub end: Seconds,
}

/// A pure edit plan: the selected mapping, the ranges actually removed and
/// the catalog actions that remove them as one batch.
#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptEditPlan {
    /// The inclusive word selection that was planned.
    pub selection: WordSelection,
    /// Cut or keep.
    pub mode: TranscriptEditMode,
    /// The selected words' source span `[start, end)`.
    pub source: (Seconds, Seconds),
    /// The selected words' timeline ranges, in timeline order.
    pub selected: Vec<MappedRange>,
    /// The ranges the plan removes, merged and in timeline order.
    pub removed: Vec<MappedRange>,
    /// Where the playhead lands after the removals: the selected mapping's
    /// start in the resulting timeline (removed ranges before it compact it).
    pub focus: Seconds,
    /// `ReplaceRange` actions in reverse timeline order (one undo batch).
    pub actions: Vec<Action>,
}

/// Map an inclusive word selection onto one track's timeline ranges.
///
/// The track's [`TimeMap`] for the transcript's asset supplies `asset_in`,
/// clip speed, gaps and trims; every source overlap becomes its timeline
/// range, in timeline order. A selection with no shown overlap is refused.
pub fn map_transcript_selection(
    project: &Project,
    track: usize,
    transcript: &Transcript,
    selection: WordSelection,
) -> Result<Vec<MappedRange>, TranscriptEditError> {
    let ranges = map_words(project, track, transcript, selection)?;
    if ranges.is_empty() {
        return Err(TranscriptEditError::NoTimelineRange {
            track,
            asset: transcript.asset,
        });
    }
    Ok(ranges)
}

/// Plan a text-based cut or keep edit. Pure: no project or store is written;
/// apply [`TranscriptEditPlan::actions`] through the normal action executor.
pub fn plan_transcript_edit(
    project: &Project,
    track: usize,
    transcript: &Transcript,
    selection: WordSelection,
    mode: TranscriptEditMode,
) -> Result<TranscriptEditPlan, TranscriptEditError> {
    validate_selection(transcript, selection)?;
    if project.timeline.track(track).is_none() {
        return Err(TranscriptEditError::TrackNotFound { track });
    }
    let source = selection_source_span(transcript, selection);
    let selected = map_words(project, track, transcript, selection)?;
    let Some(first) = selected.first() else {
        return Err(TranscriptEditError::NoTimelineRange {
            track,
            asset: transcript.asset,
        });
    };
    let removed = match mode {
        TranscriptEditMode::Cut => selected.clone(),
        TranscriptEditMode::Keep => {
            merge_ranges(keep_removed(project, track, transcript, selection)?)
        }
    };
    // Remove from the end of the timeline first: ReplaceRange ripples the
    // track, so a later start would otherwise lose its coordinates. One
    // Session batch groups these actions into one undo step.
    let actions = removed
        .iter()
        .rev()
        .map(|range| Action::ReplaceRange {
            track: range.track,
            start: secs_f64(&range.start),
            end: secs_f64(&range.end),
            segments: Vec::new(),
        })
        .collect();
    let focus = focus_after_removals(first.start, &removed);
    Ok(TranscriptEditPlan {
        selection,
        mode,
        source,
        focus,
        selected,
        removed,
        actions,
    })
}

fn validate_selection(
    transcript: &Transcript,
    selection: WordSelection,
) -> Result<(), TranscriptEditError> {
    if transcript.words.is_empty() {
        return Err(TranscriptEditError::EmptyTranscript);
    }
    if selection.first() > selection.last() {
        return Err(TranscriptEditError::ReversedSelection {
            first: selection.first(),
            last: selection.last(),
        });
    }
    let count = transcript.words.len();
    for index in [selection.first(), selection.last()] {
        if index >= count {
            return Err(TranscriptEditError::WordOutOfRange { index, count });
        }
    }
    Ok(())
}

fn selection_source_span(transcript: &Transcript, selection: WordSelection) -> (Seconds, Seconds) {
    let slice = &transcript.words[selection.first()..=selection.last()];
    let start = slice
        .iter()
        .map(|word| word.start)
        .min()
        .expect("a validated selection has at least one word");
    let end = slice
        .iter()
        .map(|word| word.end)
        .max()
        .expect("a validated selection has at least one word");
    (start, end)
}

fn map_words(
    project: &Project,
    track: usize,
    transcript: &Transcript,
    selection: WordSelection,
) -> Result<Vec<MappedRange>, TranscriptEditError> {
    validate_selection(transcript, selection)?;
    let track_ref = project
        .timeline
        .track(track)
        .ok_or(TranscriptEditError::TrackNotFound { track })?;
    let (start, end) = selection_source_span(transcript, selection);
    let map = TimeMap::from_track_for_asset(track_ref, transcript.asset)?;
    let ranges = map
        .inverse_range(&start, &end)?
        .into_iter()
        .map(|(start, end)| MappedRange { track, start, end })
        .collect();
    Ok(merge_ranges(ranges))
}

fn keep_removed(
    project: &Project,
    track: usize,
    transcript: &Transcript,
    selection: WordSelection,
) -> Result<Vec<MappedRange>, TranscriptEditError> {
    let last = transcript.words.len() - 1;
    let mut removed = Vec::new();
    if selection.first() > 0 {
        let prefix = WordSelection::new(0, selection.first() - 1)?;
        removed.extend(map_words(project, track, transcript, prefix)?);
    }
    if selection.last() < last {
        let suffix = WordSelection::new(selection.last() + 1, last)?;
        removed.extend(map_words(project, track, transcript, suffix)?);
    }
    Ok(removed)
}

/// Map a pre-edit timeline position through the removals in timeline order.
/// A removal wholly before `at` shortens it; a range that contains it lands on
/// that range's seam; later ranges cannot move it.
fn focus_after_removals(at: Seconds, removed: &[MappedRange]) -> Seconds {
    let mut at = at;
    for range in removed {
        if range.end <= at {
            let len = range.end - range.start;
            at = crate::time::checked_sub(&at, &len).unwrap_or(range.start);
        } else if range.start < at {
            at = range.start;
        } else {
            break;
        }
    }
    at
}

fn merge_ranges(mut ranges: Vec<MappedRange>) -> Vec<MappedRange> {
    ranges.sort_by(|a, b| {
        a.start
            .cmp(&b.start)
            .then(a.end.cmp(&b.end))
            .then(a.track.cmp(&b.track))
    });
    let mut merged: Vec<MappedRange> = Vec::with_capacity(ranges.len());
    for range in ranges {
        match merged.last_mut() {
            Some(last)
                if last.track == range.track && range.start <= last.end && last.end < range.end =>
            {
                last.end = range.end;
            }
            Some(last) if last.track == range.track && range.end <= last.end => {}
            _ => merged.push(range),
        }
    }
    merged
}

#[cfg(test)]
mod tests;
