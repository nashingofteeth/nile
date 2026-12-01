//! Deterministic transcript-run selection.
//!
//! This slice deliberately has no model. A candidate is a contiguous run of
//! transcript words that stays close together in time; longer runs win, then
//! earlier runs, then lower asset ids. The ordering is total, so the same
//! project and transcript always produce the same clip plan.

use nle_core::analysis::Transcript;
use nle_core::time::rational_ser;
use nle_core::{Project, Seconds, Word, format_seconds};
use serde::{Deserialize, Serialize};

use crate::error::Error;

/// One chosen source window and the words that justify it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    /// Pooled asset the window reads.
    pub asset: u32,
    /// The asset's file name, for a human reading the intent.
    pub asset_name: String,
    /// Inclusive source start, after padding and clamping.
    #[serde(with = "rational_ser")]
    pub start: Seconds,
    /// Exclusive source end, after padding and clamping.
    #[serde(with = "rational_ser")]
    pub end: Seconds,
    /// Words that form the run, in source order.
    pub words: Vec<Word>,
    /// Deterministic rank: word count first, then whole-second length.
    pub score: u64,
    /// A short one-line explanation for the intent payload.
    pub rationale: String,
}

impl Candidate {
    /// The run's text, joined for a label or title.
    pub fn label(&self) -> String {
        self.words
            .iter()
            .map(|word| word.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// How runs are grouped and padded.
#[derive(Debug, Clone, PartialEq)]
pub struct SelectOptions {
    /// A gap larger than this starts a new run.
    pub max_gap: Seconds,
    /// A run longer than this is split, so a candidate stays a short clip.
    pub max_span: Seconds,
    /// Silent head/tail added around the chosen words.
    pub padding: Seconds,
}

impl Default for SelectOptions {
    fn default() -> Self {
        Self {
            max_gap: Seconds::new(2, 5),
            max_span: Seconds::from_integer(4),
            padding: Seconds::new(1, 4),
        }
    }
}

/// Rank every usable transcript run, best first.
///
/// A transcript whose asset is missing or has no picture contributes nothing;
/// an empty transcript is skipped. The result is deterministic for a given
/// project, transcript set and options.
pub fn rank_candidates(
    project: &Project,
    transcripts: &[Transcript],
    options: &SelectOptions,
) -> Vec<Candidate> {
    let mut candidates = Vec::new();
    for transcript in transcripts {
        let Some(asset) = project
            .media
            .iter()
            .find(|asset| asset.id == transcript.asset)
        else {
            continue;
        };
        let Some(size) = asset.video_size() else {
            continue;
        };
        if size.0 == 0 || size.1 == 0 {
            continue;
        }
        let Some(duration) = asset.duration() else {
            continue;
        };
        if duration <= Seconds::from_integer(0) {
            continue;
        }
        let asset_name = asset
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| asset.path.to_string_lossy().into_owned());
        for run in runs(&transcript.words, options) {
            let Some(first) = run.first() else {
                continue;
            };
            let Some(last) = run.last() else {
                continue;
            };
            let mut start = first.start - options.padding;
            if start < Seconds::from_integer(0) {
                start = Seconds::from_integer(0);
            }
            let mut end = last.end + options.padding;
            if end > duration {
                end = duration;
            }
            if end <= start {
                continue;
            }
            let span = end - start;
            let score = run.len() as u64 * 1_000_000 + span.to_integer().max(0) as u64;
            let rationale = format!(
                "{} word(s), {}–{} s ({} s)",
                run.len(),
                format_seconds(&start),
                format_seconds(&end),
                format_seconds(&span)
            );
            candidates.push(Candidate {
                asset: asset.id,
                asset_name: asset_name.clone(),
                start,
                end,
                words: run,
                score,
                rationale,
            });
        }
    }
    candidates.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.start.cmp(&b.start))
            .then_with(|| a.asset.cmp(&b.asset))
    });
    candidates
}

/// Pick the best candidate, refusing an empty project or transcript set.
pub fn select_candidate(
    project: &Project,
    transcripts: &[Transcript],
    options: &SelectOptions,
) -> Result<Candidate, Error> {
    if transcripts.is_empty() {
        return Err(Error::NoTranscript);
    }
    rank_candidates(project, transcripts, options)
        .into_iter()
        .next()
        .ok_or(Error::NoCandidate)
}

/// Group sorted words into runs bounded by `max_gap` and `max_span`.
fn runs(words: &[Word], options: &SelectOptions) -> Vec<Vec<Word>> {
    let mut sorted: Vec<Word> = words.to_vec();
    sorted.sort_by(|a, b| {
        a.start
            .cmp(&b.start)
            .then_with(|| a.end.cmp(&b.end))
            .then_with(|| a.text.cmp(&b.text))
    });
    let mut runs: Vec<Vec<Word>> = Vec::new();
    for word in sorted {
        if word.end <= word.start || word.text.trim().is_empty() {
            continue;
        }
        let joins = runs.last().and_then(|run| {
            let first = run.first()?;
            let last = run.last()?;
            let gap = if word.start > last.end {
                word.start - last.end
            } else {
                Seconds::from_integer(0)
            };
            let span = word.end - first.start;
            (gap <= options.max_gap && span <= options.max_span).then_some(())
        });
        if joins.is_some() {
            runs.last_mut().expect("the run just matched").push(word);
        } else {
            runs.push(vec![word]);
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::media::{RawFormat, RawProbe, RawStream};
    use nle_core::{Asset, Project};

    fn word(text: &str, start: (i64, i64), end: (i64, i64)) -> Word {
        Word {
            text: text.into(),
            start: Seconds::new(start.0, start.1),
            end: Seconds::new(end.0, end.1),
        }
    }

    fn project() -> Project {
        let mut project = Project::new();
        project.media.push(Asset {
            id: 1,
            path: "cam_a.mp4".into(),
            probe: RawProbe {
                streams: vec![RawStream {
                    index: 0,
                    codec_type: Some("video".into()),
                    width: Some(320),
                    height: Some(240),
                    r_frame_rate: Some("30/1".into()),
                    ..RawStream::default()
                }],
                format: RawFormat {
                    duration: Some("6".into()),
                    ..RawFormat::default()
                },
            },
        });
        project
    }

    #[test]
    fn the_longest_run_wins_and_the_order_is_stable() {
        let transcript = Transcript::new(
            1,
            vec![
                word("first", (1, 5), (1, 2)),
                word("take", (1, 2), (4, 5)),
                word("second", (11, 5), (5, 2)),
                word("take", (5, 2), (3, 1)),
                word("is", (3, 1), (16, 5)),
                word("better", (16, 5), (4, 1)),
                word("third", (9, 2), (5, 1)),
            ],
        );
        let ranked = rank_candidates(
            &project(),
            std::slice::from_ref(&transcript),
            &SelectOptions::default(),
        );
        assert_eq!(ranked.len(), 3, "{ranked:?}");
        assert_eq!(ranked[0].label(), "second take is better");
        assert_eq!(ranked[0].start, Seconds::new(39, 20));
        assert_eq!(ranked[0].end, Seconds::new(17, 4));
        assert_eq!(
            ranked,
            rank_candidates(&project(), &[transcript], &SelectOptions::default()),
            "the same inputs rank the same way"
        );
        assert_eq!(
            select_candidate(&project(), &[], &SelectOptions::default())
                .unwrap_err()
                .to_string(),
            "no transcript is stored in the project's analysis state"
        );
    }
}
