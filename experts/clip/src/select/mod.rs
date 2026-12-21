//! Model-driven selection: prompt, chunks, normalization, gates and rank.
//!
//! The reference `select.js` is two roles: a **miner** extracts candidates from
//! transcript chunks, and a **reviewer** ranks/vetoes the pool. Both are
//! ported here; a deterministic candidate picker remains as the no-model
//! fallback in [`crate::candidate`].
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

pub(crate) mod candidate;
pub(crate) mod miner;
pub(crate) mod seed;
pub(crate) mod selection;
pub(crate) mod source;
pub(crate) mod transcript;

use nle_core::analysis::Transcript;
use nle_core::{Seconds, Word, format_seconds};
use nle_expert_kit::{ArtifactStore, fingerprint};

use self::miner::{MineReply, MineRequest, Miner};
use self::selection::{
    Constraints, Models, SELECTION_SCHEMA, SelectedClip, Selection, SelectionSource, finalize,
    normalize_candidate, tighten_candidates,
};
use self::transcript::{annotate_transcript, chunk_text, transcript_lines};
use crate::error::Error;
use crate::review::{ReviewOptions, Reviewer, review_candidates};

/// The built-in prompt when the caller does not pass `--prompt`.
pub const DEFAULT_PROMPT: &str = "Best self-contained highlights: complete tips, stories, and standout moments that make sense on their own";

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
    /// Reviewer configuration folded into the review cache key.
    pub reviewer_label: String,
    /// Whether to reuse a cached chunk or review reply.
    pub use_cache: bool,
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
            reviewer_label: "opencode".into(),
            use_cache: true,
        }
    }
}

/// Mine one transcript, normalize and gate the candidates, and return the
/// selection. A chunk that fails is recorded and does not sink the others; if
/// every chunk fails, the error names each failure instead of returning an
/// empty selection that looks like "nothing good in this show".
pub fn select_words(
    source: &SelectionSource,
    words: &[Word],
    request: &SelectRequest,
    miner: &mut dyn Miner,
    reviewer: Option<&mut dyn Reviewer>,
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
                    // A chunk failure used to be visible only as an index in
                    // the selection file. Print the cause; without it a partial
                    // mine looks like an editorial choice.
                    eprintln!("clipgen select: chunk {} failed: {error}", index + 1);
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
            if let Some(candidate) = normalize_candidate(
                &raw,
                &lines,
                words,
                request.constraints.min_dur,
                request.constraints.composite,
            ) {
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

    tighten_candidates(&mut normalized, words, &request.constraints);

    let mut review_model = "off".to_string();
    let mut review_before = None;
    let mut review_error = None;
    if let Some(reviewer) = reviewer {
        let options = ReviewOptions {
            prompt: &request.prompt,
            directives: &request.directives,
            max_clips: request.constraints.max_clips,
        };
        match review_candidates(
            normalized.clone(),
            &lines,
            &options,
            reviewer,
            cache,
            request.use_cache,
            &request.reviewer_label,
        ) {
            Ok(reviewed) => {
                normalized = reviewed.clips;
                if reviewed.reviewed {
                    review_model = reviewed.model;
                    review_before = Some(reviewed.before);
                    if let Some(value) = reviewed.cost {
                        cost += value;
                        cost_seen = true;
                    }
                    if let Some(value) = reviewed.tokens {
                        tokens += value;
                        token_seen = true;
                    }
                } else {
                    review_model = "off".into();
                }
            }
            Err(error) => {
                // Keep the unreviewed pool; the failure is visible in the file.
                review_error = Some(error.to_string());
                review_model = "error".into();
            }
        }
    }

    let mut selection = Selection {
        schema: SELECTION_SCHEMA.into(),
        prompt: request.prompt.clone(),
        prompt_hash: fingerprint(request.prompt.as_bytes()),
        asset: source.asset,
        asset_name: source.asset_name.clone(),
        asset_duration: source.asset_duration,
        asset_bytes: source.asset_bytes,
        asset_modified_ms: source.asset_modified_ms,
        transcript_hash: source.transcript_hash.clone(),
        models: Models {
            miner: if model.is_empty() {
                request.miner_label.clone()
            } else {
                model
            },
            reviewer: review_model,
        },
        cost: cost_seen.then_some(cost),
        tokens: token_seen.then_some(tokens),
        review_note: None,
        review_error,
        constraints: request.constraints.clone(),
        chunks: chunks.len(),
        failed_chunks: failures.iter().map(|(index, _)| *index).collect(),
        clips: Vec::new(),
    };
    selection.clips = finalize(
        normalized,
        &request.constraints,
        source.asset_duration,
        words,
    );
    if let Some(before) = review_before {
        selection.review_note = Some(format!("ranked {before} -> {}", selection.clips.len()));
    }
    Ok(selection)
}

fn build_ask(request: &SelectRequest, chunk: &str, index: usize, total: usize) -> String {
    let constraints = &request.constraints;
    let mut parts = vec![
        "Do not use any tools. Do not read, list, or search any files. Base your answer ONLY on the transcript chunk pasted below.".to_string(),
        "You select short shareable clips from a live craft-show transcript.".to_string(),
        format!("SHOW GOAL: {}", request.prompt),
        format!(
            "RULES: each clip must OPEN with a clear instruction or complete thought — reject filler/reaction lead-ins (\"Okay, so...\", \"This is great...\", \"It is.\", \"And ...\") and pronoun openings without antecedent; begin at the first substantive sentence. Each clip must be self-contained (understandable without the rest of the show). Cohesion beats length: a complete 30s idea beats 50s with filler — but use the full {}-{}s when the material sustains it. Silences are marked [silence Ns]: never span one inside a moment — end the moment before it or start the next after it. END each clip at the last ON-TOPIC sentence: cut trailing previews (\"next we'll...\"), fumbling, and off-topic remarks. Keep each quote under 200 characters. Transcript timestamps are TOTAL SECONDS in square brackets (e.g. [704.2]); return start/end in those same seconds — never MM:SS and never decimal minutes.",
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
            "COMPOSITES: when no single contiguous stretch makes a strong {}-{}s clip, you MAY join 2-4 separate moments into ONE narrative (e.g. the setup of a technique + its payoff, or a question + the answer given later). Each moment must be a complete sentence span of at least 6s, in chronological order, and the joined story must read naturally with no missing context. Express it as one candidate inside `clips`: {{\"moments\":[{{\"start\":number,\"end\":number}},...],\"quote\":string,\"reason\":string}}; the TOTAL of the moments is what must hit {}-{}s. End the LAST moment at its last on-topic sentence; no moment may span a marked [silence] — boundaries sit on either side of it.",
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
            // and must not be hidden behind a fresh (paid) model call. Check
            // metadata (not `Path::exists`, which reports a permission error
            // as "absent").
            let full = store.root().join(path);
            match std::fs::metadata(&full) {
                Ok(_) => Err(error.into()),
                Err(meta) if meta.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(meta) => Err(Error::Io {
                    path: full,
                    detail: meta.to_string(),
                }),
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
    use self::miner::{FixtureMiner, MineReply, RawClip};
    use self::selection::SelectedMoment;
    use super::*;
    use crate::review::{FixtureReviewer, ReviewReply, Reviewer, Verdict};
    use nle_expert_kit::ArtifactStore;
    use std::path::Path;

    fn word(text: &str, start: i64, end: i64) -> Word {
        Word {
            text: text.into(),
            start: Seconds::from_integer(start),
            end: Seconds::from_integer(end),
        }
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
        let kept = finalize(vec![clip], &constraints, None, &[]);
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
                drop_pauses: false,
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

    fn reviewer(path: &Path, ranking: Vec<Verdict>) -> FixtureReviewer {
        let reply = ReviewReply {
            ranking,
            model: "fixture".into(),
            ..ReviewReply::default()
        };
        std::fs::write(
            path,
            serde_json::to_vec(&reply).expect("review fixture json"),
        )
        .expect("write review fixture");
        FixtureReviewer::load(path).expect("fixture reviewer")
    }

    struct FailingReviewer;

    impl Reviewer for FailingReviewer {
        fn review(
            &mut self,
            _request: &crate::review::ReviewRequest,
        ) -> Result<ReviewReply, Error> {
            Err(Error::Review("model down".into()))
        }
    }

    fn split_spoken_words() -> Vec<Word> {
        spoken_words()
            .into_iter()
            .map(|mut word| {
                if word.start >= Seconds::from_integer(10) {
                    word.start += Seconds::from_integer(2);
                    word.end += Seconds::from_integer(2);
                }
                word
            })
            .collect()
    }

    fn source() -> SelectionSource {
        SelectionSource {
            asset: 7,
            asset_name: "cam_a.mp4".into(),
            asset_duration: None,
            asset_bytes: None,
            asset_modified_ms: None,
            transcript_hash: "t1-0000000000000000".into(),
        }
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
        let first = select_words(&source(), &words, &request, &mut miner, None, Some(&store))
            .expect("a selection");
        assert_eq!(first.clips.len(), 1);
        assert_eq!(miner.calls(), 1);
        let second = select_words(&source(), &words, &request, &mut miner, None, Some(&store))
            .expect("a selection");
        assert_eq!(second.clips, first.clips);
        assert_eq!(miner.calls(), 1, "the cached chunk was not mined again");
        let mut fresh = request.clone();
        fresh.use_cache = false;
        select_words(&source(), &words, &fresh, &mut miner, None, Some(&store))
            .expect("a fresh selection");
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
        let selection = select_words(&source(), &spoken_words(), &request, &mut miner, None, None)
            .expect("a partial selection");
        assert!(!selection.failed_chunks.is_empty());
        assert_eq!(selection.clips.len(), 1);
    }

    #[test]
    fn every_chunk_failing_is_an_error_not_an_empty_selection() {
        let (mut request, mut miner) = scripted(spoken_words(), Vec::new());
        request.chunk_size = 60;
        request.chunk_overlap = 0;
        let error = select_words(&source(), &spoken_words(), &request, &mut miner, None, None)
            .expect_err("all chunks failed");
        assert!(error.to_string().contains("all"), "{error}");
    }

    #[test]
    fn a_reviewer_keeps_the_ranked_candidate_and_records_provenance() {
        let (mut request, mut miner) = scripted(
            spoken_words(),
            vec![MineReply {
                clips: vec![
                    RawClip {
                        start: Some(crate::miner::ModelTime(Seconds::from_integer(0))),
                        end: Some(crate::miner::ModelTime(Seconds::from_integer(10))),
                        ..RawClip::default()
                    },
                    RawClip {
                        start: Some(crate::miner::ModelTime(Seconds::from_integer(10))),
                        end: Some(crate::miner::ModelTime(Seconds::from_integer(20))),
                        ..RawClip::default()
                    },
                ],
                model: "fixture".into(),
                ..MineReply::default()
            }],
        );
        request.constraints.max_clips = 1;
        let dir = tempfile::tempdir().expect("temp dir");
        let mut reviewer = reviewer(
            &dir.path().join("review.json"),
            vec![
                Verdict {
                    id: "1".into(),
                    keep: true,
                    reason: "the payoff".into(),
                },
                Verdict {
                    id: "0".into(),
                    keep: false,
                    reason: "filler".into(),
                },
            ],
        );
        let selection = select_words(
            &source(),
            &split_spoken_words(),
            &request,
            &mut miner,
            Some(&mut reviewer),
            None,
        )
        .expect("a reviewed selection");
        assert_eq!(selection.clips.len(), 1);
        assert_eq!(selection.clips[0].start, Seconds::from_integer(12));
        assert_eq!(selection.clips[0].reason, "the payoff");
        assert_eq!(selection.models.reviewer, "fixture");
        assert_eq!(selection.review_note.as_deref(), Some("ranked 2 -> 1"));
        assert!(selection.review_error.is_none());
    }

    #[test]
    fn a_review_failure_keeps_the_pool_and_is_visible() {
        let (mut request, mut miner) = scripted(
            spoken_words(),
            vec![MineReply {
                clips: vec![
                    RawClip {
                        start: Some(crate::miner::ModelTime(Seconds::from_integer(0))),
                        end: Some(crate::miner::ModelTime(Seconds::from_integer(10))),
                        ..RawClip::default()
                    },
                    RawClip {
                        start: Some(crate::miner::ModelTime(Seconds::from_integer(10))),
                        end: Some(crate::miner::ModelTime(Seconds::from_integer(20))),
                        ..RawClip::default()
                    },
                ],
                model: "fixture".into(),
                ..MineReply::default()
            }],
        );
        request.constraints.max_clips = 1;
        let selection = select_words(
            &source(),
            &split_spoken_words(),
            &request,
            &mut miner,
            Some(&mut FailingReviewer),
            None,
        )
        .expect("the unreviewed pool survives");
        assert_eq!(selection.clips.len(), 1, "finalize still applies the cap");
        assert_eq!(selection.models.reviewer, "error");
        assert!(selection.review_note.is_none());
        assert!(
            selection
                .review_error
                .as_deref()
                .is_some_and(|error| error.contains("model down")),
            "{:?}",
            selection.review_error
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
    #[test]
    fn the_miner_prompt_rejects_filler_and_reaction_lead_ins() {
        let request = SelectRequest::default();
        let ask = build_ask(&request, "[0.0] hi", 0, 1);
        assert!(ask.contains("reject filler/reaction lead-ins"), "{ask}");
        assert!(
            ask.contains("\"Okay, so...\"")
                && ask.contains("\"This is great...\"")
                && ask.contains("\"It is.\""),
            "{ask}"
        );
        assert!(
            ask.contains("begin at the first substantive sentence"),
            "{ask}"
        );
    }
    struct PoolReviewer {
        seen: String,
        calls: usize,
    }

    impl Reviewer for PoolReviewer {
        fn review(&mut self, request: &crate::review::ReviewRequest) -> Result<ReviewReply, Error> {
            self.calls += 1;
            self.seen = request.ask.clone();
            Ok(ReviewReply {
                ranking: vec![Verdict {
                    id: "0".into(),
                    keep: true,
                    reason: "kept".into(),
                }],
                model: "fixture".into(),
                ..ReviewReply::default()
            })
        }
    }

    #[test]
    fn a_reviewer_sees_trimmed_and_split_candidates() {
        let words = vec![
            word("This", 0, 1),
            word("is", 1, 2),
            word("great", 2, 3),
            word("to", 3, 4),
            word("learn.", 4, 5),
            word("So", 6, 7),
            word("fold", 7, 8),
            word("the", 8, 9),
            word("strip.", 9, 10),
            word("Then", 14, 15),
            word("brush", 15, 16),
            word("the", 16, 17),
            word("fringe.", 17, 18),
            word("Next", 24, 25),
            word("cut.", 25, 26),
        ];
        let (mut request, mut miner) = scripted(
            words.clone(),
            vec![MineReply {
                clips: vec![
                    RawClip {
                        start: Some(crate::miner::ModelTime(Seconds::from_integer(0))),
                        end: Some(crate::miner::ModelTime(Seconds::from_integer(18))),
                        ..RawClip::default()
                    },
                    RawClip {
                        start: Some(crate::miner::ModelTime(Seconds::from_integer(24))),
                        end: Some(crate::miner::ModelTime(Seconds::from_integer(26))),
                        ..RawClip::default()
                    },
                ],
                model: "fixture".into(),
                ..MineReply::default()
            }],
        );
        request.constraints = Constraints {
            max_clips: 1,
            min_dur: Seconds::from_integer(4),
            max_dur: Seconds::from_integer(60),
            pad: Seconds::from_integer(0),
            composite: true,
            drop_pauses: true,
        };
        let mut reviewer = PoolReviewer {
            seen: String::new(),
            calls: 0,
        };
        let selection = select_words(
            &source(),
            &words,
            &request,
            &mut miner,
            Some(&mut reviewer),
            None,
        )
        .expect("a tightened selection");
        assert_eq!(reviewer.calls, 1);
        assert!(
            !reviewer.seen.contains("This is great"),
            "lead-in is gone before review: {}",
            reviewer.seen
        );
        assert!(
            !reviewer.seen.contains("dead air inside"),
            "the internal pause is split before review: {}",
            reviewer.seen
        );
        assert!(
            reviewer
                .seen
                .contains("COMPOSITE of 2 moments: 6.0->10.0 + 14.0->18.0"),
            "{}",
            reviewer.seen
        );
        assert_eq!(selection.clips.len(), 1);
        assert_eq!(selection.clips[0].moments.len(), 2);
        assert_eq!(selection.clips[0].start, Seconds::from_integer(6));
    }
}
