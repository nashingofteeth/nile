//! Model-driven selection: prompt, chunks, normalization, gates and rank.
//!
//! The reference `select.js` is two roles: a **miner** extracts candidates from
//! transcript chunks, and a **reviewer** ranks/vetoes the pool. This slice
//! ports the miner half plus every deterministic gate; the reviewer is a later
//! slice. A deterministic candidate picker remains as the no-model fallback in
//! [`crate::candidate`].
//!
//! Why mine chunks rather than the whole transcript? A long show overflows a
//! context window; overlapping chunks keep a sentence that straddles a
//! boundary visible to at least one call. The overlap is why the same moment
//! can be mined twice, and why [`finalize`] still removes overlap by start
//! order instead of trusting the model to be unique.
//!
//! Model output is untrusted data. Every candidate is snapped to sentence
//! edges, length-gated, deduped and checked against its own quote. A model
//! that read `11:44` as `11.44` produces a window whose quote matches nothing;
//! dropping it is the difference between a clip and a random 11-second shot.

use nle_core::analysis::Transcript;
use nle_core::time::rational_ser;
use nle_core::{Seconds, Word, format_seconds};
use nle_expert_kit::{ArtifactStore, fingerprint};
use serde::{Deserialize, Serialize};

use crate::error::Error;
use crate::miner::{MineReply, MineRequest, Miner, RawClip};
use crate::transcript::{
    Line, PhraseOptions, annotate_transcript, chunk_text, full_quote, phrase_end_near,
    quote_coverage, snap, transcript_lines,
};

/// The payload schema of a selection file.
pub const SELECTION_SCHEMA: &str = "clip.selection/1";

/// The built-in prompt when the caller does not pass `--prompt`.
pub const DEFAULT_PROMPT: &str = "Best self-contained highlights: complete tips, stories, and standout moments that make sense on their own";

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
    /// Roles/models that produced the clips.
    pub models: Models,
    /// Provider-reported cost, when any was reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<f64>,
    /// Provider-reported token count, when any was reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u64>,
    /// The gates applied after mining.
    pub constraints: Constraints,
    /// How many chunks were mined.
    pub chunks: usize,
    /// 1-based chunk numbers that failed; empty when the whole run landed.
    pub failed_chunks: Vec<usize>,
    /// Kept candidates, in time order.
    pub clips: Vec<SelectedClip>,
}

/// One mining run's inputs.
#[derive(Debug, Clone, PartialEq)]
pub struct SelectRequest {
    /// Editorial goal (default [`DEFAULT_PROMPT`]).
    pub prompt: String,
    /// Duration/cap gates.
    pub constraints: Constraints,
    /// Active directives distilled from feedback; authoritative for the miner.
    pub directives: Vec<String>,
    /// Characters per prompt chunk.
    pub chunk_size: usize,
    /// Characters shared by adjacent chunks.
    pub chunk_overlap: usize,
    /// Miner configuration folded into the cache key.
    pub miner_label: String,
    /// Whether to reuse a cached chunk reply.
    pub use_cache: bool,
    /// Clamp a padded window to the asset's duration.
    pub asset_duration: Option<Seconds>,
}

impl Default for SelectRequest {
    fn default() -> Self {
        Self {
            prompt: DEFAULT_PROMPT.into(),
            constraints: Constraints::default(),
            directives: Vec::new(),
            chunk_size: 10_000,
            chunk_overlap: 600,
            miner_label: "opencode".into(),
            use_cache: true,
            asset_duration: None,
        }
    }
}

/// Mine one transcript, normalize and gate the candidates, and return the
/// selection. A chunk that fails is recorded and does not sink the others; if
/// every chunk fails, the error names each failure instead of returning an
/// empty selection that looks like "nothing good in this show".
pub fn select_words(
    words: &[Word],
    request: &SelectRequest,
    miner: &mut dyn Miner,
    cache: Option<&ArtifactStore>,
) -> Result<Selection, Error> {
    if request.prompt.trim().is_empty() {
        return Err(Error::Invalid("--prompt must not be empty".into()));
    }
    let lines = transcript_lines(words);
    if lines.is_empty() {
        return Err(Error::EmptyTranscript);
    }
    let text = annotate_transcript(&lines, Seconds::new(3, 2));
    let chunks = chunk_text(&text, request.chunk_size, request.chunk_overlap);
    if chunks.is_empty() {
        return Err(Error::EmptyTranscript);
    }

    let mut normalized: Vec<SelectedClip> = Vec::new();
    let mut failures: Vec<(usize, String)> = Vec::new();
    let mut model = String::new();
    let mut cost = 0.0_f64;
    let mut cost_seen = false;
    let mut tokens = 0_u64;
    let mut token_seen = false;

    for (index, chunk) in chunks.iter().enumerate() {
        let ask = build_ask(request, chunk, index, chunks.len());
        let key = cache_key(request, &ask);
        let hit = if request.use_cache {
            cached(cache, &key)?
        } else {
            None
        };
        let reply = match hit {
            Some(reply) => reply,
            None => match miner.mine(&MineRequest {
                ask,
                index,
                total: chunks.len(),
            }) {
                Ok(reply) => {
                    if let Some(store) = cache
                        && request.use_cache
                    {
                        store_reply(store, &key, &reply)?;
                    }
                    reply
                }
                Err(error) => {
                    failures.push((index + 1, error.to_string()));
                    continue;
                }
            },
        };
        if model.is_empty() && !reply.model.is_empty() {
            model = reply.model;
        }
        if let Some(value) = reply.cost {
            cost += value;
            cost_seen = true;
        }
        if let Some(value) = reply.tokens {
            tokens += value;
            token_seen = true;
        }
        for raw in reply.clips {
            if let Some(candidate) =
                normalize_candidate(&raw, &lines, words, request.constraints.min_dur)
            {
                normalized.push(candidate);
            }
        }
    }

    if failures.len() == chunks.len() {
        let detail = failures
            .iter()
            .map(|(index, detail)| format!("chunk {index}: {detail}"))
            .collect::<Vec<_>>()
            .join("; ");
        return Err(Error::Mining(format!(
            "all {} chunk(s) failed: {detail}",
            chunks.len()
        )));
    }

    let mut selection = Selection {
        schema: SELECTION_SCHEMA.into(),
        prompt: request.prompt.clone(),
        prompt_hash: fingerprint(request.prompt.as_bytes()),
        models: Models {
            miner: if model.is_empty() {
                request.miner_label.clone()
            } else {
                model
            },
            reviewer: "off".into(),
        },
        cost: cost_seen.then_some(cost),
        tokens: token_seen.then_some(tokens),
        constraints: request.constraints.clone(),
        chunks: chunks.len(),
        failed_chunks: failures.iter().map(|(index, _)| *index).collect(),
        clips: Vec::new(),
    };
    selection.clips = finalize(normalized, &request.constraints, request.asset_duration);
    Ok(selection)
}

/// Normalize one raw candidate. Returns `None` when it is unusable:
/// no finite span, every moment under four seconds, a total under half the
/// minimum duration, or a quote that does not match its own window.
pub fn normalize_candidate(
    raw: &RawClip,
    lines: &[Line],
    words: &[Word],
    min_dur: Seconds,
) -> Option<SelectedClip> {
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
        let start = snap(lines, start);
        let snapped_end = snap(lines, end);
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
    if quote_coverage(lines, &quote_text, span_start, span_end) < 0.2 {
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
) -> Vec<SelectedClip> {
    let zero = Seconds::from_integer(0);
    let mut padded: Vec<SelectedClip> = Vec::new();
    for mut clip in candidates {
        if clip.moments.is_empty() {
            clip.start = (clip.start - constraints.pad).max(zero);
            clip.end += constraints.pad;
        } else {
            let last = clip.moments.len() - 1;
            for (index, moment) in clip.moments.iter_mut().enumerate() {
                if index == 0 {
                    moment.start = (moment.start - constraints.pad).max(zero);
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
            continue;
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

fn build_ask(request: &SelectRequest, chunk: &str, index: usize, total: usize) -> String {
    let constraints = &request.constraints;
    let mut parts = vec![
        "Do not use any tools. Do not read, list, or search any files. Base your answer ONLY on the transcript chunk pasted below.".to_string(),
        "You select short shareable clips from a live craft-show transcript.".to_string(),
        format!("SHOW GOAL: {}", request.prompt),
        format!(
            "RULES: each clip must OPEN with a clear instruction or complete thought — reject openings like \"And ...\", \"So this is ...\", or a pronoun without antecedent. Each clip must be self-contained (understandable without the rest of the show). Cohesion beats length: a complete 30s idea beats 50s with filler — but use the full {}-{}s when the material sustains it. Silences are marked [silence Ns]: never span one inside a moment — end the moment before it or start the next after it. END each clip at the last ON-TOPIC sentence: cut trailing previews (\"next we'll...\"), fumbling, and off-topic remarks. Keep each quote under 200 characters. Transcript timestamps are TOTAL SECONDS in square brackets (e.g. [704.2]); return start/end in those same seconds — never MM:SS and never decimal minutes.",
            format_seconds(&constraints.min_dur),
            format_seconds(&constraints.max_dur)
        ),
    ];
    if !request.directives.is_empty() {
        parts.push(format!(
            "SHOW DIRECTIVES (authoritative, distilled from the presenter's feedback):\n{}",
            request
                .directives
                .iter()
                .map(|rule| format!("- {rule}"))
                .collect::<Vec<_>>()
                .join("\n")
        ));
    }
    if constraints.composite {
        parts.push(format!(
            "COMPOSITES: when no single contiguous stretch makes a strong {}-{}s clip, you MAY join 2-4 separate moments into ONE narrative (e.g. the setup of a technique + its payoff, or a question + the answer given later). Each moment must be a complete sentence span of at least 6s, in chronological order, and the joined story must read naturally with no missing context. Express it as {{\"moments\":[{{\"start\":number,\"end\":number}},...],\"quote\":string,\"reason\":string}}; the TOTAL of the moments is what must hit {}-{}s. End the LAST moment at its last on-topic sentence; no moment may span a marked [silence] — boundaries sit on either side of it.",
            format_seconds(&constraints.min_dur),
            format_seconds(&constraints.max_dur),
            format_seconds(&constraints.min_dur),
            format_seconds(&constraints.max_dur)
        ));
    }
    parts.push(
        "Return ONLY the JSON object, no explanation: {\"clips\":[{\"start\":number,\"end\":number,\"quote\":string,\"reason\":string}]}"
            .to_string(),
    );
    format!(
        "{}\nTRANSCRIPT CHUNK {}/{}:\n{}",
        parts.join("\n\n"),
        index + 1,
        total,
        chunk
    )
}

fn cache_key(request: &SelectRequest, ask: &str) -> String {
    let key = format!("{}\n{ask}", request.miner_label);
    format!("cache/select/{}.json", fingerprint(key.as_bytes()))
}

fn cached(store: Option<&ArtifactStore>, path: &str) -> Result<Option<MineReply>, Error> {
    let Some(store) = store else {
        return Ok(None);
    };
    match store.read(path) {
        Ok(bytes) => {
            let reply = serde_json::from_slice(&bytes).map_err(|error| Error::Json {
                path: store.root().join(path),
                detail: error.to_string(),
            })?;
            Ok(Some(reply))
        }
        Err(error) => {
            // A missing file is a cache miss; any other read failure is real
            // and must not be hidden behind a fresh (paid) model call.
            if store.root().join(path).exists() {
                Err(error.into())
            } else {
                Ok(None)
            }
        }
    }
}

fn store_reply(store: &ArtifactStore, path: &str, reply: &MineReply) -> Result<(), Error> {
    let bytes = serde_json::to_vec(reply)
        .map_err(|error| Error::Invalid(format!("serializing a cached reply: {error}")))?;
    store.put("select cache", path, &bytes)?;
    Ok(())
}

/// The transcript whose words a selection should mine: the longest one, with
/// the lowest asset id breaking a tie. A show can pool several transcripts;
/// the programme/mic take usually has the most words.
pub fn pick_transcript(transcripts: &[Transcript]) -> Option<&Transcript> {
    transcripts.iter().max_by(|a, b| {
        a.words
            .len()
            .cmp(&b.words.len())
            .then_with(|| b.asset.cmp(&a.asset))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::miner::{FixtureMiner, MineReply, RawClip, RawMoment};
    use nle_expert_kit::ArtifactStore;

    fn word(text: &str, start: i64, end: i64) -> Word {
        Word {
            text: text.into(),
            start: Seconds::from_integer(start),
            end: Seconds::from_integer(end),
        }
    }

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
        assert!(normalize_candidate(&bad, &lines(), &[], Seconds::from_integer(45)).is_none());
        let good = RawClip {
            start: Some(crate::miner::ModelTime(Seconds::from_integer(700))),
            end: Some(crate::miner::ModelTime(Seconds::from_integer(720))),
            ..bad
        };
        let clip = normalize_candidate(&good, &lines(), &[], Seconds::from_integer(20))
            .expect("a kept clip");
        assert!(clip.start >= Seconds::from_integer(700));
        assert!(clip.end <= Seconds::from_integer(720));
        assert!(clip.quote.contains("ruby crepe"));
    }

    #[test]
    fn composite_moments_are_sorted_and_deduped() {
        let raw = RawClip {
            moments: vec![
                RawMoment {
                    start: Some(crate::miner::ModelTime(Seconds::from_integer(11))),
                    end: Some(crate::miner::ModelTime(Seconds::from_integer(20))),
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
        let clip = normalize_candidate(&raw, &lines(), &[], Seconds::from_integer(10))
            .expect("a kept composite");
        assert!(clip.is_composite());
        assert_eq!(clip.moments[0].start, Seconds::from_integer(11));
        assert_eq!(clip.moments[1].start, Seconds::from_integer(700));
        assert_eq!(clip.start, Seconds::from_integer(11));
        // `snap(710)` ties between the 700 and 720 edges and takes the
        // earlier one, so the four-second floor puts the end at 704.
        assert_eq!(clip.end, Seconds::from_integer(704));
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
        );
        assert_eq!(kept.len(), 1, "the window past the asset is dropped");
        assert_eq!(kept[0].end, Seconds::from_integer(6));
    }

    #[test]
    fn finalize_pads_only_the_outer_composite_edges() {
        let constraints = Constraints {
            min_dur: Seconds::from_integer(4),
            max_dur: Seconds::from_integer(60),
            pad: Seconds::from_integer(1),
            ..Constraints::default()
        };
        let clip = SelectedClip {
            id: String::new(),
            start: Seconds::from_integer(10),
            end: Seconds::from_integer(40),
            quote: "q".into(),
            reason: "r".into(),
            moments: vec![
                SelectedMoment {
                    start: Seconds::from_integer(10),
                    end: Seconds::from_integer(20),
                    quote: "a".into(),
                },
                SelectedMoment {
                    start: Seconds::from_integer(30),
                    end: Seconds::from_integer(40),
                    quote: "b".into(),
                },
            ],
            score: 0.0,
            approved: false,
        };
        let kept = finalize(vec![clip], &constraints, None);
        assert_eq!(kept[0].moments[0].start, Seconds::from_integer(9));
        assert_eq!(kept[0].moments[0].end, Seconds::from_integer(20));
        assert_eq!(kept[0].moments[1].start, Seconds::from_integer(30));
        assert_eq!(kept[0].moments[1].end, Seconds::from_integer(41));
    }

    fn scripted(words: Vec<Word>, chunks: Vec<MineReply>) -> (SelectRequest, FixtureMiner) {
        let dir = tempfile::tempdir().expect("a temp dir");
        let path = dir.path().join("fixture.json");
        std::fs::write(
            &path,
            serde_json::to_vec(&serde_json::json!({ "chunks": chunks })).expect("json"),
        )
        .expect("write fixture");
        let request = SelectRequest {
            constraints: Constraints {
                max_clips: 2,
                min_dur: Seconds::from_integer(4),
                max_dur: Seconds::from_integer(60),
                pad: Seconds::from_integer(0),
                composite: false,
            },
            chunk_size: 10_000,
            chunk_overlap: 0,
            ..SelectRequest::default()
        };
        let _ = words;
        (request, FixtureMiner::load(&path).expect("fixture miner"))
    }

    fn spoken_words() -> Vec<Word> {
        (0..20)
            .map(|i| word(&format!("word{i}"), i * 2, i * 2 + 2))
            .collect()
    }

    #[test]
    fn a_cached_rerun_makes_no_model_call() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let store = ArtifactStore::open(dir.path()).expect("a store");
        let (request, mut miner) = scripted(
            spoken_words(),
            vec![MineReply {
                clips: vec![RawClip {
                    start: Some(crate::miner::ModelTime(Seconds::from_integer(0))),
                    end: Some(crate::miner::ModelTime(Seconds::from_integer(10))),
                    ..RawClip::default()
                }],
                model: "fixture".into(),
                ..MineReply::default()
            }],
        );
        let words = spoken_words();
        let first = select_words(&words, &request, &mut miner, Some(&store)).expect("a selection");
        assert_eq!(first.clips.len(), 1);
        assert_eq!(miner.calls(), 1);
        let second = select_words(&words, &request, &mut miner, Some(&store)).expect("a selection");
        assert_eq!(second.clips, first.clips);
        assert_eq!(miner.calls(), 1, "the cached chunk was not mined again");
        let mut fresh = request.clone();
        fresh.use_cache = false;
        select_words(&words, &fresh, &mut miner, Some(&store)).expect("a fresh selection");
        assert_eq!(miner.calls(), 2, "--no-cache forces a model call");
    }

    #[test]
    fn a_failed_chunk_is_reported_and_the_others_survive() {
        let (mut request, mut miner) = scripted(
            spoken_words(),
            vec![MineReply {
                clips: vec![RawClip {
                    start: Some(crate::miner::ModelTime(Seconds::from_integer(0))),
                    end: Some(crate::miner::ModelTime(Seconds::from_integer(10))),
                    ..RawClip::default()
                }],
                model: "fixture".into(),
                ..MineReply::default()
            }],
        );
        request.chunk_size = 60;
        request.chunk_overlap = 0;
        let selection =
            select_words(&spoken_words(), &request, &mut miner, None).expect("a partial selection");
        assert!(!selection.failed_chunks.is_empty());
        assert_eq!(selection.clips.len(), 1);
    }

    #[test]
    fn every_chunk_failing_is_an_error_not_an_empty_selection() {
        let (mut request, mut miner) = scripted(spoken_words(), Vec::new());
        request.chunk_size = 60;
        request.chunk_overlap = 0;
        let error = select_words(&spoken_words(), &request, &mut miner, None)
            .expect_err("all chunks failed");
        assert!(error.to_string().contains("all"), "{error}");
    }

    #[test]
    fn selection_round_trips_with_exact_times() {
        let selection = Selection {
            schema: SELECTION_SCHEMA.into(),
            prompt: "p".into(),
            prompt_hash: "0123456789abcdef".into(),
            models: Models {
                miner: "fixture".into(),
                reviewer: "off".into(),
            },
            cost: None,
            tokens: None,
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

    #[test]
    fn the_longest_transcript_wins_with_the_lowest_asset_breaking_a_tie() {
        let a = Transcript::new(1, vec![word("one", 0, 1)]);
        let b = Transcript::new(2, vec![word("one", 0, 1), word("two", 1, 2)]);
        let c = Transcript::new(3, vec![word("red", 0, 1), word("herring", 1, 2)]);
        let longest = [a.clone(), b.clone(), c.clone()];
        assert_eq!(
            pick_transcript(&longest).map(|t| t.asset),
            Some(2),
            "longest wins"
        );
        // Two words each: the lower asset id breaks the tie.
        let tie = [c, b];
        assert_eq!(pick_transcript(&tie).map(|t| t.asset), Some(2));
    }
}
