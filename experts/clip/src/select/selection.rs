//! Kept candidates: normalization, duration/quote/overlap gates and rank.
//!
//! Model output is untrusted data. Every raw candidate is snapped to sentence
//! edges, length-gated, deduped and checked against its own quote. A model
//! that read `11:44` as `11.44` produces a window whose quote matches nothing;
//! dropping it is the difference between a clip and a random 11-second shot.
//! The selection is data: it is never pre-approved.

use nle_core::time::rational_ser;
use nle_core::{Seconds, Word};
use serde::{Deserialize, Serialize};

use crate::miner::RawClip;
use crate::transcript::{
    Line, PhraseOptions, full_quote, pad_sentence_start, phrase_end_near, quote_coverage_windows,
    snap_end, snap_start, trim_lead_in,
};

/// The payload schema of a selection file.
pub const SELECTION_SCHEMA: &str = "clip.selection/3";

/// Selection constraints, mirroring clipgen's `--max-clips`/duration flags.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Constraints {
    /// Keep at most this many candidates.
    pub max_clips: usize,
    /// Shortest complete clip the miner should aim for.
    #[serde(with = "rational_ser")]
    pub min_dur: Seconds,
    /// Longest single clip (before pad).
    #[serde(with = "rational_ser")]
    pub max_dur: Seconds,
    /// Silent head/tail added on the outer edges.
    #[serde(with = "rational_ser")]
    pub pad: Seconds,
    /// Whether the miner may join non-contiguous moments.
    pub composite: bool,
    /// Split internal pauses of 1.5 s or more out of selected windows.
    #[serde(default, skip_serializing_if = "is_false")]
    pub drop_pauses: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl Default for Constraints {
    fn default() -> Self {
        Self {
            max_clips: 5,
            min_dur: Seconds::from_integer(45),
            max_dur: Seconds::from_integer(60),
            pad: Seconds::new(3, 2),
            composite: true,
            drop_pauses: false,
        }
    }
}

/// One kept moment of a composite candidate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SelectedMoment {
    /// Moment start, source seconds.
    #[serde(with = "rational_ser")]
    pub start: Seconds,
    /// Moment end, source seconds.
    #[serde(with = "rational_ser")]
    pub end: Seconds,
    /// Spoken text inside this moment.
    pub quote: String,
}

/// One kept candidate, ready for a human to review.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SelectedClip {
    /// Stable `clip_01`-style id assigned after the time sort.
    pub id: String,
    /// Padded source start.
    #[serde(with = "rational_ser")]
    pub start: Seconds,
    /// Padded source end.
    #[serde(with = "rational_ser")]
    pub end: Seconds,
    /// Spoken text that justifies the window.
    pub quote: String,
    /// The miner's reason, kept verbatim for review.
    pub reason: String,
    /// Present only for a composite (two or more non-contiguous moments).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moments: Vec<SelectedMoment>,
    /// Rank score, descending with start order in the output.
    pub score: f64,
    /// Always `false`: approval happens on the intent, not the selection.
    pub approved: bool,
}

impl SelectedClip {
    /// Total spoken duration: the sum of moments, or the single span.
    pub fn duration(&self) -> Seconds {
        if self.moments.is_empty() {
            self.end - self.start
        } else {
            self.moments
                .iter()
                .fold(Seconds::from_integer(0), |total, moment| {
                    total + (moment.end - moment.start)
                })
        }
    }

    /// Whether this is a composite (more than one moment).
    pub fn is_composite(&self) -> bool {
        self.moments.len() > 1
    }

    fn span_moments(&self) -> Vec<(Seconds, Seconds)> {
        if self.moments.is_empty() {
            vec![(self.start, self.end)]
        } else {
            self.moments
                .iter()
                .map(|moment| (moment.start, moment.end))
                .collect()
        }
    }
}

/// What the miner used and the constraints it mined under.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Models {
    /// The miner's model id (or the configured label).
    pub miner: String,
    /// Reviewer role; `off` until the review pass lands.
    pub reviewer: String,
}

/// A complete, reviewable selection, written under the expert workspace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Selection {
    /// Payload schema, [`SELECTION_SCHEMA`].
    pub schema: String,
    /// The editorial goal given to the miner.
    pub prompt: String,
    /// Stable fingerprint of the prompt (FNV-1a 64, 16 hex digits).
    pub prompt_hash: String,
    /// Pooled asset the source times belong to.
    pub asset: u32,
    /// The asset's file name; checked with the metadata below.
    pub asset_name: String,
    /// The asset's duration when it was mined.
    #[serde(default, with = "rational_ser::opt")]
    pub asset_duration: Option<Seconds>,
    /// The asset's byte length when it was mined.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_bytes: Option<u64>,
    /// The asset file's modification time (unix milliseconds) when mined.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_modified_ms: Option<u64>,
    /// Content address of the transcript the words came from.
    pub transcript_hash: String,
    /// Roles/models that produced the clips.
    pub models: Models,
    /// Provider-reported cost, when any was reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<f64>,
    /// Provider-reported token count, when any was reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u64>,
    /// A short review note (`ranked 12 -> 5`), when a review ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_note: Option<String>,
    /// Why the review was skipped or failed, when it did not produce a pool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_error: Option<String>,
    /// The gates applied after mining.
    pub constraints: Constraints,
    /// How many chunks were mined.
    pub chunks: usize,
    /// 1-based chunk numbers that failed; empty when the whole run landed.
    pub failed_chunks: Vec<usize>,
    /// Kept candidates, in time order.
    pub clips: Vec<SelectedClip>,
}

/// The media/transcript identity a selection is tied to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionSource {
    /// Pooled asset id.
    pub asset: u32,
    /// The pooled file's name.
    pub asset_name: String,
    /// The asset's duration, when the project knew it.
    pub asset_duration: Option<Seconds>,
    /// The asset's byte length, when it was readable.
    pub asset_bytes: Option<u64>,
    /// The asset file's modification time (unix milliseconds).
    pub asset_modified_ms: Option<u64>,
    /// The transcript's content address.
    pub transcript_hash: String,
}

/// Normalize one raw candidate. Returns `None` when it is unusable:
/// no finite span, every moment under four seconds, a total under half the
/// minimum duration, a quote that does not match its own window, or a
/// composite when composites are disabled.
pub fn normalize_candidate(
    raw: &RawClip,
    lines: &[Line],
    words: &[Word],
    min_dur: Seconds,
    composite: bool,
) -> Option<SelectedClip> {
    let is_composite_raw = raw.moments.len() > 1;
    if !composite && is_composite_raw {
        return None;
    }
    let raw_moments: Vec<(Seconds, Seconds)> = if raw.moments.is_empty() {
        match (raw.start, raw.end) {
            (Some(start), Some(end)) => vec![(start.0, end.0)],
            _ => Vec::new(),
        }
    } else {
        raw.moments
            .iter()
            .filter_map(|moment| Some((moment.start?.0, moment.end?.0)))
            .collect()
    };

    let four = Seconds::from_integer(4);
    let mut moments: Vec<SelectedMoment> = Vec::new();
    for (start, end) in raw_moments {
        if end <= start {
            continue;
        }
        // A composite's moment is a deliberate window; a transcript line can
        // be a whole 50 s beat, so snapping outward would swallow the rest of
        // the lesson. Keep the model's edge (bounded line head) and let
        // phrase_end_near do only its small completion.
        let start = if is_composite_raw {
            let snapped = snap_start(lines, start);
            if start - snapped <= Seconds::from_integer(3) {
                snapped
            } else {
                start
            }
        } else {
            snap_start(lines, start)
        };
        let snapped_end = if is_composite_raw {
            let line_end = snap_end(lines, end);
            // Complete the sentence when it is close; a 50 s transcript line
            // must not swallow the rest of the lesson.
            if line_end - end <= Seconds::from_integer(10) {
                line_end
            } else {
                end
            }
        } else {
            snap_end(lines, end)
        };
        let end = phrase_end_near(snapped_end, words, PhraseOptions::default());
        let end = end.max(start + four);

        if end - start < four {
            continue;
        }
        moments.push(SelectedMoment {
            start,
            end,
            quote: full_quote(lines, start, end),
        });
    }
    moments.sort_by_key(|moment| moment.start);
    moments.dedup_by(|later, earlier| later.start < earlier.end);
    if moments.is_empty() {
        return None;
    }
    let total = moments
        .iter()
        .fold(Seconds::from_integer(0), |total, moment| {
            total + (moment.end - moment.start)
        });
    if total < min_dur / Seconds::from_integer(2) {
        return None;
    }

    let span_start = moments[0].start;
    let span_end = moments[moments.len() - 1].end;
    let quote_text = raw.quote.clone().unwrap_or_else(|| {
        moments
            .iter()
            .map(|moment| moment.quote.clone())
            .collect::<Vec<_>>()
            .join(" ")
    });
    let windows: Vec<(Seconds, Seconds)> = if moments.len() > 1 {
        moments
            .iter()
            .map(|moment| (moment.start, moment.end))
            .collect()
    } else {
        vec![(span_start, span_end)]
    };
    if quote_coverage_windows(lines, &quote_text, &windows) < 0.2 {
        return None;
    }
    let quote = moments
        .iter()
        .map(|moment| moment.quote.as_str())
        .filter(|quote| !quote.is_empty())
        .collect::<Vec<_>>()
        .join(" … ");
    let quote = if quote.is_empty() {
        raw.quote.clone().unwrap_or_default()
    } else {
        quote
    };
    let mut clip = SelectedClip {
        id: String::new(),
        start: span_start,
        end: span_end,
        quote,
        reason: raw.reason.clone().unwrap_or_default(),
        moments: Vec::new(),
        score: 0.0,
        approved: false,
    };
    if moments.len() > 1 {
        clip.moments = moments;
    }
    Some(clip)
}

/// Pad outer edges, drop overlong/overlapping candidates, cap, then sort by
/// time and assign ids.
///
/// Overlap is judged moment-vs-moment, not on a composite's wide start..end
/// span: otherwise a composite would block every clip between its moments.
/// Rank order is preserved (first wins an overlap), then output is sorted by
/// time, matching the reference.
pub fn finalize(
    candidates: Vec<SelectedClip>,
    constraints: &Constraints,
    asset_duration: Option<Seconds>,
    words: &[Word],
) -> Vec<SelectedClip> {
    if constraints.max_clips == 0 {
        return Vec::new();
    }
    let zero = Seconds::from_integer(0);
    let mut padded: Vec<SelectedClip> = Vec::new();
    for mut clip in candidates {
        if clip.moments.is_empty() {
            clip.start = pad_sentence_start(words, (clip.start - constraints.pad).max(zero));
            clip.start = trim_lead_in(words, clip.start, clip.end);
            clip.end += constraints.pad;
        } else {
            let last = clip.moments.len() - 1;
            for (index, moment) in clip.moments.iter_mut().enumerate() {
                if index == 0 {
                    moment.start =
                        pad_sentence_start(words, (moment.start - constraints.pad).max(zero));
                    moment.start = trim_lead_in(words, moment.start, moment.end);
                }
                if index == last {
                    moment.end += constraints.pad;
                }
            }
            clip.start = clip.moments[0].start;
            clip.end = clip.moments[last].end;
        }
        if let Some(duration) = asset_duration {
            // A hallucinated window past the asset would otherwise become a
            // negative span once its end clamps; clamp both edges and drop
            // moments that disappear, then collapse a now-single moment.
            if clip.moments.is_empty() {
                clip.start = clip.start.min(duration);
                clip.end = clip.end.min(duration);
            } else {
                let mut moments = std::mem::take(&mut clip.moments);
                moments.retain_mut(|moment| {
                    moment.start = moment.start.min(duration);
                    moment.end = moment.end.min(duration);
                    moment.end > moment.start
                });
                if moments.len() > 1 {
                    clip.start = moments[0].start;
                    clip.end = moments[moments.len() - 1].end;
                    clip.moments = moments;
                } else if let Some(moment) = moments.pop() {
                    clip.start = moment.start;
                    clip.end = moment.end;
                } else {
                    clip.start = duration;
                    clip.end = duration;
                }
            }
        }
        if constraints.drop_pauses && constraints.composite {
            split_internal_pauses(&mut clip, words);
        }
        if clip.end <= clip.start {
            continue;
        }
        padded.push(clip);
    }

    let mut kept: Vec<SelectedClip> = Vec::new();
    for clip in padded {
        // The asset clamp can turn a hallucinated window into a sliver; the
        // same half-minimum gate that normalization applies must run again.
        if clip.duration() < constraints.min_dur / Seconds::from_integer(2) {
            continue;
        }
        let moment_count = if clip.moments.is_empty() {
            1
        } else {
            clip.moments.len()
        };
        let limit = constraints.max_dur
            + constraints.pad * Seconds::from_integer(2 * moment_count as i64)
            + Seconds::from_integer(5);
        if clip.duration() > limit {
            continue;
        }
        if kept
            .iter()
            .any(|other| overlaps(other, &clip, Seconds::from_integer(2)))
        {
            // Composites are allowed (and asked for) only when the run is
            // multi-moment. When one overlaps a kept single, the composite
            // wins if it brings material outside that single: the narrative
            // join is richer than the single it happens to reuse. A composite
            // that is wholly inside the single (or overlaps a kept composite)
            // is still dropped.
            let overlapping: Vec<usize> = kept
                .iter()
                .enumerate()
                .filter(|(_, other)| overlaps(other, &clip, Seconds::from_integer(2)))
                .map(|(index, _)| index)
                .collect();
            let prefer = constraints.composite
                && clip.moments.len() > 1
                && overlapping.iter().all(|index| {
                    kept[*index].moments.is_empty()
                        && adds_outside(&clip, &kept[*index], Seconds::from_integer(2))
                });
            if prefer {
                for index in overlapping.into_iter().rev() {
                    kept.remove(index);
                }
            } else {
                continue;
            }
        }
        kept.push(clip);
        if kept.len() >= constraints.max_clips {
            break;
        }
    }

    kept.sort_by_key(|clip| clip.start);
    for (index, clip) in kept.iter_mut().enumerate() {
        clip.id = format!("clip_{:02}", index + 1);
        clip.score = 1.0 - index as f64 * 0.05;
    }
    kept
}

/// Split any selected span at internal pauses, converting the clip into a
/// composite of the spoken pieces. Outer window padding is kept; a split is
/// skipped unless every resulting piece is at least four seconds.
fn split_internal_pauses(clip: &mut SelectedClip, words: &[Word]) {
    let spans = clip.span_moments();
    let mut windows: Vec<(Seconds, Seconds, String)> = Vec::new();
    let mut changed = false;
    for (start, end) in spans {
        if let Some(pieces) = pause_pieces(start, end, words) {
            changed = true;
            for (piece_start, piece_end) in pieces {
                windows.push((
                    piece_start,
                    piece_end,
                    words_span_text(words, piece_start, piece_end),
                ));
            }
        } else {
            windows.push((start, end, words_span_text(words, start, end)));
        }
    }
    if !changed || windows.len() < 2 {
        return;
    }
    clip.moments = windows
        .iter()
        .map(|(start, end, quote)| SelectedMoment {
            start: *start,
            end: *end,
            quote: quote.clone(),
        })
        .collect();
    clip.start = windows[0].0;
    clip.end = windows[windows.len() - 1].1;
    clip.quote = moments_quote(&clip.moments);
}

/// Tighten freshly normalized candidates before they reach the reviewer:
/// trim reaction lead-ins and (when requested) split internal pauses so the
/// reviewer sees the same clean ranges/quotes finalize will keep.
pub(crate) fn tighten_candidates(
    clips: &mut [SelectedClip],
    words: &[Word],
    constraints: &Constraints,
) {
    for clip in clips {
        if clip.moments.is_empty() {
            let trimmed = trim_lead_in(words, clip.start, clip.end);
            if trimmed > clip.start {
                clip.start = trimmed;
                let quote = words_span_text(words, clip.start, clip.end);
                if !quote.is_empty() {
                    clip.quote = quote;
                }
            }
        } else if let Some(first) = clip.moments.first_mut() {
            let trimmed = trim_lead_in(words, first.start, first.end);
            if trimmed > first.start {
                first.start = trimmed;
                let quote = words_span_text(words, first.start, first.end);
                if !quote.is_empty() {
                    first.quote = quote;
                }
                clip.start = trimmed;
                clip.quote = moments_quote(&clip.moments);
            }
        }
        if constraints.drop_pauses && constraints.composite {
            split_internal_pauses(clip, words);
        }
    }
}

fn moments_quote(moments: &[SelectedMoment]) -> String {
    moments
        .iter()
        .map(|moment| moment.quote.as_str())
        .filter(|quote| !quote.is_empty())
        .collect::<Vec<_>>()
        .join(" … ")
}

fn pause_pieces(start: Seconds, end: Seconds, words: &[Word]) -> Option<Vec<(Seconds, Seconds)>> {
    let threshold = Seconds::new(3, 2);
    let min_piece = Seconds::from_integer(4);
    let mut inside: Vec<&Word> = words
        .iter()
        .filter(|word| {
            word.end > start
                && word.start < end
                && word.end > word.start
                && !word.text.trim().is_empty()
        })
        .collect();
    if inside.len() < 2 {
        return None;
    }
    inside.sort_by(|left, right| {
        (&left.start, &left.end, &left.text).cmp(&(&right.start, &right.end, &right.text))
    });
    let mut groups: Vec<(Seconds, Seconds)> = Vec::new();
    for word in inside {
        match groups.last_mut() {
            Some((_, group_end)) if word.start - *group_end < threshold => {
                if word.end > *group_end {
                    *group_end = word.end;
                }
            }
            _ => groups.push((word.start, word.end)),
        }
    }
    if groups.len() < 2 {
        return None;
    }
    let count = groups.len();
    let mut windows = Vec::with_capacity(count);
    for (index, (first_start, last_end)) in groups.into_iter().enumerate() {
        let piece_start = if index == 0 { start } else { first_start };
        let piece_end = if index + 1 == count { end } else { last_end };
        windows.push((piece_start, piece_end));
    }
    if windows
        .iter()
        .any(|(piece_start, piece_end)| *piece_end - *piece_start < min_piece)
    {
        return None;
    }
    Some(windows)
}

fn words_span_text(words: &[Word], start: Seconds, end: Seconds) -> String {
    let mut inside: Vec<&Word> = words
        .iter()
        .filter(|word| word.end > start && word.start < end && !word.text.trim().is_empty())
        .collect();
    inside.sort_by(|left, right| {
        (&left.start, &left.end, &left.text).cmp(&(&right.start, &right.end, &right.text))
    });
    inside
        .iter()
        .map(|word| word.text.trim())
        .collect::<Vec<_>>()
        .join(" ")
}

fn overlaps(a: &SelectedClip, b: &SelectedClip, tolerance: Seconds) -> bool {
    a.span_moments().iter().any(|(a_start, a_end)| {
        b.span_moments()
            .iter()
            .any(|(b_start, b_end)| *a_start < *b_end - tolerance && *b_start < *a_end - tolerance)
    })
}

/// Whether a composite has a moment that the single clip does not cover.
fn adds_outside(composite: &SelectedClip, single: &SelectedClip, tolerance: Seconds) -> bool {
    let covered = single.span_moments();
    composite.span_moments().iter().any(|(start, end)| {
        !covered.iter().any(|(other_start, other_end)| {
            *start < *other_end - tolerance && *other_start < *end - tolerance
        })
    })
}

#[cfg(test)]
#[path = "selection_composite_tests.rs"]
mod composite_preference_tests;
#[cfg(test)]
#[path = "selection_tests.rs"]
mod tests;
