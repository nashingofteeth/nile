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
    snap_end, snap_start,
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
}

impl Default for Constraints {
    fn default() -> Self {
        Self {
            max_clips: 5,
            min_dur: Seconds::from_integer(45),
            max_dur: Seconds::from_integer(60),
            pad: Seconds::new(3, 2),
            composite: true,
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
            clip.end += constraints.pad;
        } else {
            let last = clip.moments.len() - 1;
            for (index, moment) in clip.moments.iter_mut().enumerate() {
                if index == 0 {
                    moment.start =
                        pad_sentence_start(words, (moment.start - constraints.pad).max(zero));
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
mod tests {
    use super::*;
    use crate::miner::RawMoment;

    fn lines() -> Vec<Line> {
        vec![
            Line {
                start: Seconds::from_integer(700),
                end: Seconds::from_integer(720),
                text: "Take two sheets of ruby crepe paper and fuse them with your iron. Then cut petals."
                    .into(),
            },
            Line {
                start: Seconds::from_integer(11),
                end: Seconds::from_integer(71),
                text: "I just need like, ugly ends cut off. We have a bunch more for her to make too."
                    .into(),
            },
        ]
    }

    #[test]
    fn a_quote_absent_from_its_window_is_dropped() {
        let bad = RawClip {
            start: Some(crate::miner::ModelTime(Seconds::from_integer(11))),
            end: Some(crate::miner::ModelTime(Seconds::from_integer(71))),
            quote: Some("two sheets ruby crepe paper fuse them with your iron".into()),
            reason: Some("x".into()),
            moments: Vec::new(),
        };
        assert!(
            normalize_candidate(&bad, &lines(), &[], Seconds::from_integer(45), true).is_none()
        );
        let good = RawClip {
            start: Some(crate::miner::ModelTime(Seconds::from_integer(700))),
            end: Some(crate::miner::ModelTime(Seconds::from_integer(720))),
            ..bad
        };
        let clip = normalize_candidate(&good, &lines(), &[], Seconds::from_integer(20), true)
            .expect("a kept clip");
        assert!(clip.start >= Seconds::from_integer(700));
        assert!(clip.end <= Seconds::from_integer(720));
        assert!(clip.quote.contains("ruby crepe"));
    }

    #[test]
    fn a_window_inside_a_long_line_keeps_its_span() {
        let lines = [Line {
            start: Seconds::from_integer(700),
            end: Seconds::from_integer(720),
            text: "one long segment with a complete thought".into(),
        }];
        let raw = RawClip {
            start: Some(crate::miner::ModelTime(Seconds::from_integer(710))),
            end: Some(crate::miner::ModelTime(Seconds::from_integer(715))),
            ..RawClip::default()
        };
        let clip = normalize_candidate(&raw, &lines, &[], Seconds::from_integer(10), true)
            .expect("the sentence, not a four-second sliver");
        assert_eq!(clip.start, Seconds::from_integer(700));
        assert_eq!(clip.end, Seconds::from_integer(720));
    }

    #[test]
    fn a_composite_quote_must_come_from_its_moments() {
        let lines = vec![
            Line {
                start: Seconds::from_integer(10),
                end: Seconds::from_integer(20),
                text: "alpha bravo charlie delta echo".into(),
            },
            Line {
                start: Seconds::from_integer(300),
                end: Seconds::from_integer(310),
                text: "zebra yakko xray whiskey violet".into(),
            },
            Line {
                start: Seconds::from_integer(700),
                end: Seconds::from_integer(710),
                text: "foxtrot golf hotel india juliet".into(),
            },
        ];
        let raw = RawClip {
            moments: vec![
                RawMoment {
                    start: Some(crate::miner::ModelTime(Seconds::from_integer(10))),
                    end: Some(crate::miner::ModelTime(Seconds::from_integer(20))),
                },
                RawMoment {
                    start: Some(crate::miner::ModelTime(Seconds::from_integer(700))),
                    end: Some(crate::miner::ModelTime(Seconds::from_integer(710))),
                },
            ],
            quote: Some("zebra yakko xray whiskey violet".into()),
            ..RawClip::default()
        };
        assert!(
            normalize_candidate(&raw, &lines, &[], Seconds::from_integer(10), true).is_none(),
            "words between the two moments do not validate the composite"
        );
    }

    #[test]
    fn a_composite_is_refused_when_composites_are_disabled() {
        let raw = RawClip {
            moments: vec![
                RawMoment {
                    start: Some(crate::miner::ModelTime(Seconds::from_integer(11))),
                    end: Some(crate::miner::ModelTime(Seconds::from_integer(71))),
                },
                RawMoment {
                    start: Some(crate::miner::ModelTime(Seconds::from_integer(700))),
                    end: Some(crate::miner::ModelTime(Seconds::from_integer(710))),
                },
            ],
            ..RawClip::default()
        };
        assert!(
            normalize_candidate(&raw, &lines(), &[], Seconds::from_integer(10), false).is_none()
        );
    }

    #[test]
    fn composite_moments_are_sorted_and_deduped() {
        let raw = RawClip {
            moments: vec![
                RawMoment {
                    start: Some(crate::miner::ModelTime(Seconds::from_integer(11))),
                    end: Some(crate::miner::ModelTime(Seconds::from_integer(71))),
                },
                RawMoment {
                    start: Some(crate::miner::ModelTime(Seconds::from_integer(700))),
                    end: Some(crate::miner::ModelTime(Seconds::from_integer(710))),
                },
            ],
            quote: Some("ugly ends cut off ruby crepe paper fuse them iron".into()),
            reason: Some("two thoughts".into()),
            ..RawClip::default()
        };
        let clip = normalize_candidate(&raw, &lines(), &[], Seconds::from_integer(10), true)
            .expect("a kept composite");
        assert!(clip.is_composite());
        assert_eq!(clip.moments[0].start, Seconds::from_integer(11));
        assert_eq!(clip.moments[1].start, Seconds::from_integer(700));
        assert_eq!(clip.start, Seconds::from_integer(11));
        assert_eq!(clip.end, Seconds::from_integer(720));
    }

    #[test]
    fn a_composite_moment_end_inside_a_long_line_stays_near_the_request() {
        let lines = vec![
            Line {
                start: Seconds::from_integer(0),
                end: Seconds::from_integer(60),
                text: "moss covering the foam".into(),
            },
            Line {
                start: Seconds::from_integer(60),
                end: Seconds::from_integer(70),
                text: "next".into(),
            },
        ];
        let raw = RawClip {
            moments: vec![
                RawMoment {
                    start: Some(crate::miner::ModelTime(Seconds::from_integer(1))),
                    end: Some(crate::miner::ModelTime(Seconds::from_integer(5))),
                },
                RawMoment {
                    start: Some(crate::miner::ModelTime(Seconds::from_integer(10))),
                    end: Some(crate::miner::ModelTime(Seconds::from_integer(12))),
                },
            ],
            quote: Some("moss".into()),
            reason: Some("two parts".into()),
            ..RawClip::default()
        };
        let clip = normalize_candidate(&raw, &lines, &[], Seconds::from_integer(4), true)
            .expect("a composite");
        assert_eq!(clip.moments[1].start, Seconds::from_integer(10));
        assert_eq!(
            clip.moments[1].end,
            Seconds::from_integer(14),
            "a 48 s line must not extend the moment; the 4 s floor does"
        );
    }

    #[test]
    fn finalize_pads_outer_edges_drops_overlap_and_assigns_ids() {
        let constraints = Constraints {
            max_clips: 2,
            min_dur: Seconds::from_integer(4),
            max_dur: Seconds::from_integer(60),
            pad: Seconds::from_integer(1),
            composite: false,
        };
        let clip = |start: i64, end: i64| SelectedClip {
            id: String::new(),
            start: Seconds::from_integer(start),
            end: Seconds::from_integer(end),
            quote: "q".into(),
            reason: "r".into(),
            moments: Vec::new(),
            score: 0.0,
            approved: false,
        };
        let kept = finalize(
            vec![clip(10, 20), clip(19, 30), clip(40, 50)],
            &constraints,
            None,
            &[],
        );
        assert_eq!(kept.len(), 2, "the overlapping clip is dropped");
        assert_eq!(kept[0].id, "clip_01");
        assert_eq!(kept[0].start, Seconds::from_integer(9), "padded head");
        assert_eq!(kept[0].end, Seconds::from_integer(21), "padded tail");
        assert_eq!(kept[1].id, "clip_02");
        assert_eq!(kept[1].score, 0.95);
        assert!(!kept[0].approved);
    }

    #[test]
    fn finalize_padding_expands_to_the_sentence_head() {
        let constraints = Constraints {
            max_clips: 1,
            min_dur: Seconds::from_integer(1),
            max_dur: Seconds::from_integer(60),
            pad: Seconds::new(3, 2),
            ..Constraints::default()
        };
        let words = vec![
            Word {
                text: "Previous.".into(),
                start: Seconds::from_integer(2),
                end: Seconds::new(9, 2),
            },
            Word {
                text: "Target".into(),
                start: Seconds::from_integer(5),
                end: Seconds::new(26, 5),
            },
            Word {
                text: "answer.".into(),
                start: Seconds::new(26, 5),
                end: Seconds::new(11, 2),
            },
        ];
        let clip = SelectedClip {
            id: String::new(),
            start: Seconds::from_integer(5),
            end: Seconds::new(11, 2),
            quote: "q".into(),
            reason: "r".into(),
            moments: Vec::new(),
            score: 0.0,
            approved: false,
        };
        let kept = finalize(
            vec![clip],
            &constraints,
            Some(Seconds::from_integer(6)),
            &words,
        );
        assert_eq!(kept.len(), 1);
        assert_eq!(
            kept[0].start,
            Seconds::from_integer(2),
            "padded 3.5 lies inside the previous sentence, so the clip opens at 2.0"
        );
    }

    #[test]
    fn finalize_drops_a_window_past_the_asset_and_clamps_the_rest() {
        let constraints = Constraints {
            min_dur: Seconds::from_integer(4),
            max_dur: Seconds::from_integer(60),
            pad: Seconds::from_integer(1),
            ..Constraints::default()
        };
        let clip = |start: i64, end: i64| SelectedClip {
            id: String::new(),
            start: Seconds::from_integer(start),
            end: Seconds::from_integer(end),
            quote: "q".into(),
            reason: "r".into(),
            moments: Vec::new(),
            score: 0.0,
            approved: false,
        };
        let kept = finalize(
            vec![clip(0, 20), clip(100, 110)],
            &constraints,
            Some(Seconds::from_integer(6)),
            &[],
        );
        assert_eq!(kept.len(), 1, "the window past the asset is dropped");
        assert_eq!(kept[0].end, Seconds::from_integer(6));

        let sliver = finalize(
            vec![clip(5, 110)],
            &Constraints {
                min_dur: Seconds::from_integer(45),
                max_dur: Seconds::from_integer(60),
                pad: Seconds::from_integer(0),
                ..Constraints::default()
            },
            Some(Seconds::from_integer(6)),
            &[],
        );
        assert!(
            sliver.is_empty(),
            "a clamp must not leave a sub-minimum sliver"
        );
    }

    #[test]
    fn finalize_with_zero_max_clips_is_empty() {
        let constraints = Constraints {
            max_clips: 0,
            pad: Seconds::from_integer(0),
            ..Constraints::default()
        };
        let clip = SelectedClip {
            id: String::new(),
            start: Seconds::from_integer(10),
            end: Seconds::from_integer(20),
            quote: "q".into(),
            reason: "r".into(),
            moments: Vec::new(),
            score: 0.0,
            approved: false,
        };
        assert!(finalize(vec![clip], &constraints, None, &[]).is_empty());
    }

    #[test]
    fn selection_round_trips_with_exact_times() {
        let selection = Selection {
            schema: SELECTION_SCHEMA.into(),
            prompt: "p".into(),
            prompt_hash: "0123456789abcdef".into(),
            asset: 7,
            asset_name: "cam_a.mp4".into(),
            asset_duration: None,
            asset_bytes: None,
            asset_modified_ms: None,
            transcript_hash: "t1-0000000000000000".into(),
            models: Models {
                miner: "fixture".into(),
                reviewer: "off".into(),
            },
            cost: None,
            tokens: None,
            review_note: None,
            review_error: None,
            constraints: Constraints::default(),
            chunks: 1,
            failed_chunks: Vec::new(),
            clips: vec![SelectedClip {
                id: "clip_01".into(),
                start: Seconds::new(3, 2),
                end: Seconds::from_integer(20),
                quote: "q".into(),
                reason: "r".into(),
                moments: Vec::new(),
                score: 1.0,
                approved: false,
            }],
        };
        let json = serde_json::to_string(&selection).expect("serialize");
        assert!(json.contains("\"3/2\""), "{json}");
        assert_eq!(
            serde_json::from_str::<Selection>(&json).expect("parse"),
            selection
        );
    }
}

#[cfg(test)]
mod composite_preference_tests {
    use super::*;

    fn single(start: i64, end: i64) -> SelectedClip {
        SelectedClip {
            id: String::new(),
            start: Seconds::from_integer(start),
            end: Seconds::from_integer(end),
            quote: "q".into(),
            reason: "r".into(),
            moments: Vec::new(),
            score: 0.0,
            approved: false,
        }
    }

    fn composite(moments: &[(i64, i64)]) -> SelectedClip {
        let moments: Vec<SelectedMoment> = moments
            .iter()
            .map(|(start, end)| SelectedMoment {
                start: Seconds::from_integer(*start),
                end: Seconds::from_integer(*end),
                quote: "m".into(),
            })
            .collect();
        SelectedClip {
            id: String::new(),
            start: moments[0].start,
            end: moments[moments.len() - 1].end,
            quote: "q".into(),
            reason: "two-part lesson".into(),
            moments,
            score: 0.0,
            approved: false,
        }
    }

    fn constraints(composite: bool) -> Constraints {
        Constraints {
            max_clips: 3,
            min_dur: Seconds::from_integer(4),
            max_dur: Seconds::from_integer(60),
            pad: Seconds::from_integer(0),
            composite,
        }
    }

    #[test]
    fn a_composite_that_adds_a_moment_replaces_the_overlapping_single() {
        let kept = finalize(
            vec![single(40, 50), composite(&[(10, 20), (40, 50)])],
            &constraints(true),
            None,
            &[],
        );
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert_eq!(kept[0].moments.len(), 2, "the join survives: {kept:?}");
        assert_eq!(kept[0].reason, "two-part lesson");
    }

    #[test]
    fn a_composite_wholly_inside_a_single_is_dropped() {
        let kept = finalize(
            vec![single(5, 60), composite(&[(10, 20), (30, 40)])],
            &constraints(true),
            None,
            &[],
        );
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert!(kept[0].moments.is_empty(), "the single stays: {kept:?}");
    }

    #[test]
    fn a_composite_replaces_every_single_it_overlaps() {
        let kept = finalize(
            vec![
                single(10, 20),
                single(40, 50),
                composite(&[(10, 20), (40, 50)]),
            ],
            &constraints(true),
            None,
            &[],
        );
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert_eq!(kept[0].moments.len(), 2);
    }
}
