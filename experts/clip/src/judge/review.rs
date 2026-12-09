//! The reviewer pass: rank, veto and sharpen a mined candidate pool.
//!
//! Mining is mechanical and local to a chunk, so it can keep the earliest
//! clips on a long show. The reviewer sees the first 30 candidates and either
//! ranks/vetoes the pool; the caller's `finalize` still applies the cap, so a
//! later drop can be backfilled from the reviewed overflow.
//! Candidates past 30 are not eligible for this pass (a chunked review can
//! lift that limit later); keeping them unreviewed would let an unseen clip
//! fill the cap.
//! It never invents a clip: every kept candidate is one the miner produced.
//!
//! A reviewer failure is reported, not fatal. The caller keeps the unreviewed
//! pool and records `review_error`, which is better than losing a show to one
//! stalled model call. A review that vetoes everything is treated as a
//! malfunction and falls back to the first two local picks, matching clipgen.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use nle_expert_kit::{ArtifactStore, fingerprint};
use serde::{Deserialize, Serialize, de};

use crate::error::Error;
use crate::miner::{parse_stream, run_with_timeout};
use crate::selection::SelectedClip;
use crate::transcript::{Line, one_decimal, silence_inside};

/// One review request: a ready-to-send ask over the candidate pool.
#[derive(Debug, Clone)]
pub struct ReviewRequest {
    /// Prompt plus every candidate.
    pub ask: String,
}

/// One ranked candidate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Verdict {
    /// Candidate index, as a string or JSON number. A missing id is skipped
    /// rather than discarding the rest of the ranking.
    #[serde(default, deserialize_with = "id_string")]
    pub id: String,
    /// `false` vetoes the candidate; a missing value keeps it.
    #[serde(default = "default_true")]
    pub keep: bool,
    /// The reviewer's rewritten reason.
    #[serde(default)]
    pub reason: String,
}

fn default_true() -> bool {
    true
}

fn id_string<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    match value {
        serde_json::Value::String(text) => Ok(text),
        serde_json::Value::Number(number) => Ok(number.to_string()),
        serde_json::Value::Null => Ok(String::new()),
        other => Err(de::Error::custom(format!(
            "candidate id must be a string or number, got {other}"
        ))),
    }
}

/// What a reviewer returned.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ReviewReply {
    /// The ranking; a missing array is an error at parse time.
    #[serde(default)]
    pub ranking: Vec<Verdict>,
    /// Model id, when known.
    #[serde(default)]
    pub model: String,
    /// Provider-reported cost.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<f64>,
    /// Provider-reported token count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u64>,
}

/// The review model boundary.
pub trait Reviewer {
    /// Review one candidate pool.
    fn review(&mut self, request: &ReviewRequest) -> Result<ReviewReply, Error>;
}

/// The real backend: `opencode run --format json`.
#[derive(Debug, Clone)]
pub struct OpencodeReviewer {
    /// Binary to run.
    pub bin: std::path::PathBuf,
    /// Optional `provider/model`.
    pub model: Option<String>,
    /// Agent pinned for the call (`general` keeps plan-mode chatter out).
    pub agent: String,
    /// Deadline for the call.
    pub timeout: Duration,
}

impl OpencodeReviewer {
    /// A reviewer using `opencode` from `PATH`.
    pub fn new(model: Option<String>, timeout: Duration) -> Self {
        Self {
            bin: std::path::PathBuf::from("opencode"),
            model,
            agent: "general".into(),
            timeout,
        }
    }
}

impl Reviewer for OpencodeReviewer {
    fn review(&mut self, request: &ReviewRequest) -> Result<ReviewReply, Error> {
        let mut command = Command::new(&self.bin);
        command
            .arg("run")
            .arg("--format")
            .arg("json")
            .arg("--title")
            .arg("clipgen review");
        if let Some(model) = &self.model {
            command.arg("--model").arg(model);
        }
        command.arg("--agent").arg(&self.agent);
        command.arg("--").arg(&request.ask);
        let stdout = run_with_timeout(command, self.timeout)?;
        let stream = parse_stream(&stdout);
        let mut reply = parse_ranking(&stream.text).map_err(|detail| {
            Error::Review(format!(
                "{detail} (cost {}, tokens {})",
                stream.cost.map_or("?".into(), |cost| cost.to_string()),
                stream
                    .tokens
                    .map_or("?".into(), |tokens| tokens.to_string())
            ))
        })?;
        reply.cost = stream.cost;
        reply.tokens = stream.tokens;
        if reply.model.is_empty() {
            reply.model = self
                .model
                .clone()
                .unwrap_or_else(|| "configured".to_string());
        }
        Ok(reply)
    }
}

/// Replay one recorded review (`{"ranking":[...]}`).
#[derive(Debug, Clone, Default)]
pub struct FixtureReviewer {
    reply: ReviewReply,
    calls: usize,
}

impl FixtureReviewer {
    /// Load a recorded ranking.
    pub fn load(path: &Path) -> Result<Self, Error> {
        let text = std::fs::read_to_string(path).map_err(|error| Error::Io {
            path: path.to_path_buf(),
            detail: error.to_string(),
        })?;
        let reply: ReviewReply = serde_json::from_str(&text).map_err(|error| Error::Json {
            path: path.to_path_buf(),
            detail: error.to_string(),
        })?;
        if reply.ranking.is_empty() {
            return Err(Error::Review(format!(
                "{} has an empty ranking",
                path.display()
            )));
        }
        Ok(Self { reply, calls: 0 })
    }

    /// How many times the fixture was consulted.
    pub fn calls(&self) -> usize {
        self.calls
    }
}

impl Reviewer for FixtureReviewer {
    fn review(&mut self, _request: &ReviewRequest) -> Result<ReviewReply, Error> {
        self.calls += 1;
        Ok(self.reply.clone())
    }
}

/// Candidate-gate options for a review.
#[derive(Debug, Clone, Copy)]
pub struct ReviewOptions<'a> {
    /// The editorial goal.
    pub prompt: &'a str,
    /// Active feedback directives.
    pub directives: &'a [String],
    /// Keep at most this many.
    pub max_clips: usize,
}

/// A reviewed pool.
#[derive(Debug, Clone, PartialEq)]
pub struct Reviewed {
    /// The kept candidates, reviewer order preserved.
    pub clips: Vec<SelectedClip>,
    /// The total pool before the first-30 cut.
    pub before: usize,
    /// Model id, or `off` when the review was skipped.
    pub model: String,
    /// A short human note (`ranked 12 -> 5`).
    pub note: String,
    /// Whether a model was actually consulted.
    pub reviewed: bool,
    /// Provider-reported cost.
    pub cost: Option<f64>,
    /// Provider-reported tokens.
    pub tokens: Option<u64>,
}

/// Rank and veto a normalized pool, or skip a pool already at the cap.
///
/// A cache hit still counts as reviewed (the answer is the recorded one). The
/// first 30 candidates are eligible, matching clipgen; the rest are dropped
/// and reported in the note. The returned pool may exceed `max_clips` so the
/// caller's `finalize` can backfill a candidate it drops.
pub fn review_candidates(
    clips: Vec<SelectedClip>,
    lines: &[Line],
    options: &ReviewOptions<'_>,
    reviewer: &mut dyn Reviewer,
    cache: Option<&ArtifactStore>,
    use_cache: bool,
    label: &str,
) -> Result<Reviewed, Error> {
    if clips.len() <= options.max_clips || options.max_clips == 0 {
        let before = clips.len();
        let mut clips = clips;
        if options.max_clips == 0 {
            clips.clear();
        }
        return Ok(Reviewed {
            before,
            clips,
            model: "off".into(),
            note: String::new(),
            reviewed: false,
            cost: None,
            tokens: None,
        });
    }
    let mut clips = clips;
    let before = clips.len();
    clips.truncate(30);
    let pool = clips;
    let ask = build_ask(&pool, lines, options);
    let key = cache_key(label, &ask);
    let (reply, from_cache) = match cached(cache, &key, use_cache)? {
        Some(reply) => (reply, true),
        None => (reviewer.review(&ReviewRequest { ask })?, false),
    };
    let fallback: Vec<SelectedClip> = pool.iter().take(2).cloned().collect();
    let mut remaining: BTreeMap<usize, SelectedClip> = pool.into_iter().enumerate().collect();
    let mut kept = Vec::new();
    let mut decided = 0;
    for verdict in &reply.ranking {
        let Ok(index) = verdict.id.trim().parse::<usize>() else {
            continue;
        };
        let Some(mut clip) = remaining.remove(&index) else {
            continue;
        };
        decided += 1;
        if !verdict.keep {
            continue;
        }
        if !verdict.reason.trim().is_empty() {
            clip.reason = verdict.reason.trim().to_string();
        }
        kept.push(clip);
    }
    if decided == 0 {
        return Err(Error::Review(format!(
            "the ranking named no candidate in the pool (cost {}, tokens {})",
            reply.cost.map_or("?".into(), |cost| cost.to_string()),
            reply.tokens.map_or("?".into(), |tokens| tokens.to_string())
        )));
    }
    kept.extend(remaining.into_values());
    // A review that vetoes everything is a malfunction, not a verdict.
    if kept.is_empty() {
        kept = fallback;
    }
    // Cache only after the ranking is semantically valid; a bad reply must
    // not poison every later run until --no-cache.
    if !from_cache
        && use_cache
        && let Some(store) = cache
        && let Err(error) = store_reply(store, &key, &reply)
    {
        eprintln!("warning: could not cache the review: {error}");
    }
    Ok(Reviewed {
        before,
        note: format!("ranked {before} -> {}", kept.len()),
        clips: kept,
        model: if reply.model.is_empty() {
            label.to_string()
        } else {
            reply.model
        },
        reviewed: true,
        cost: reply.cost,
        tokens: reply.tokens,
    })
}

fn build_ask(pool: &[SelectedClip], lines: &[Line], options: &ReviewOptions<'_>) -> String {
    let mut parts = vec![
        "Do not use any tools. Do not read, list, or search any files. Base your answer ONLY on the candidate list pasted below.".to_string(),
        "You are reviewing candidate clips from a live craft-show transcript.".to_string(),
        format!("SHOW GOAL: {}", options.prompt),
        format!(
            "Keep at most {}. Rank best-first — cohesion first: a complete shorter clip outranks a longer one with filler. VETO (keep:false) any clip that cannot stand alone without the rest of the show, any COMPOSITE whose joined moments don't read as one natural story, and any single-span clip whose marked dead air separates unrelated thoughts (the pieces on either side don't belong together). Rewrite each kept reason to name the SPECIFIC technique or moment (<=140 chars).",
            options.max_clips
        ),
    ];
    if !options.directives.is_empty() {
        parts.push(format!(
            "SHOW DIRECTIVES (authoritative, from the presenter's feedback):\n{}",
            options
                .directives
                .iter()
                .map(|rule| format!("- {rule}"))
                .collect::<Vec<_>>()
                .join("\n")
        ));
    }
    parts.push("Return ONLY JSON, no explanation: {\"ranking\":[{\"id\":\"<candidate id>\",\"keep\":true,\"reason\":\"...\"}]}".to_string());
    let candidates = pool
        .iter()
        .enumerate()
        .map(|(index, clip)| {
            let range = if clip.is_composite() {
                format!(
                    "COMPOSITE of {} moments: {} ({}s total)",
                    clip.moments.len(),
                    clip.moments
                        .iter()
                        .map(|moment| format!(
                            "{}->{}",
                            one_decimal(&moment.start),
                            one_decimal(&moment.end)
                        ))
                        .collect::<Vec<_>>()
                        .join(" + "),
                    one_decimal(&clip.duration())
                )
            } else {
                let silence =
                    silence_inside(lines, clip.start, clip.end, nle_core::Seconds::new(3, 2));
                let air = if silence.longest >= nle_core::Seconds::new(5, 2) {
                    format!(
                        " [dead air inside: ~{}s, longest {}s]",
                        one_decimal(&silence.total),
                        one_decimal(&silence.longest)
                    )
                } else {
                    String::new()
                };
                format!(
                    "{} -> {} ({}s){}",
                    one_decimal(&clip.start),
                    one_decimal(&clip.end),
                    one_decimal(&clip.duration()),
                    air
                )
            };
            format!(
                "--- candidate {index} {range} ---\nquote: {}\nmining reason: {}",
                clip.quote.chars().take(400).collect::<String>(),
                clip.reason.chars().take(200).collect::<String>()
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    parts.push(format!("CANDIDATES (id, range, quote):\n{candidates}"));
    parts.join("\n\n")
}

fn parse_ranking(text: &str) -> Result<ReviewReply, String> {
    let start = text.find('{').ok_or("no JSON object in the response")?;
    let end = text.rfind('}').ok_or("no JSON object in the response")?;
    if end < start {
        return Err("the JSON object is unterminated".into());
    }
    #[derive(Deserialize)]
    struct Envelope {
        ranking: Vec<Verdict>,
    }
    let envelope: Envelope = serde_json::from_str(&text[start..=end])
        .map_err(|error| format!("ranking JSON did not parse: {error}"))?;
    if envelope.ranking.is_empty() {
        return Err("the ranking is empty".into());
    }
    Ok(ReviewReply {
        ranking: envelope.ranking,
        ..ReviewReply::default()
    })
}

fn cache_key(label: &str, ask: &str) -> String {
    let key = format!("{label}\n{ask}");
    format!("cache/review/{}.json", fingerprint(key.as_bytes()))
}

fn cached(
    store: Option<&ArtifactStore>,
    path: &str,
    use_cache: bool,
) -> Result<Option<ReviewReply>, Error> {
    if !use_cache {
        return Ok(None);
    }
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

fn store_reply(store: &ArtifactStore, path: &str, reply: &ReviewReply) -> Result<(), Error> {
    let bytes = serde_json::to_vec(reply)
        .map_err(|error| Error::Invalid(format!("serializing a review reply: {error}")))?;
    store.put("review cache", path, &bytes)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::Seconds;

    fn clip(start: i64, end: i64, reason: &str) -> SelectedClip {
        SelectedClip {
            id: String::new(),
            start: Seconds::from_integer(start),
            end: Seconds::from_integer(end),
            quote: format!("quote {start}"),
            reason: reason.into(),
            moments: Vec::new(),
            score: 0.0,
            approved: false,
        }
    }

    fn options<'a>(prompt: &'a str, max_clips: usize) -> ReviewOptions<'a> {
        ReviewOptions {
            prompt,
            directives: &[],
            max_clips,
        }
    }

    fn reply(ranking: Vec<Verdict>) -> ReviewReply {
        ReviewReply {
            ranking,
            model: "fixture".into(),
            ..ReviewReply::default()
        }
    }

    #[test]
    fn a_pool_at_the_cap_is_not_reviewed() {
        let mut reviewer = FixtureReviewer {
            reply: reply(vec![Verdict {
                id: "0".into(),
                keep: false,
                reason: "no".into(),
            }]),
            calls: 0,
        };
        let reviewed = review_candidates(
            vec![clip(0, 5, "a")],
            &[],
            &options("p", 1),
            &mut reviewer,
            None,
            false,
            "fixture",
        )
        .expect("a selection");
        assert!(!reviewed.reviewed);
        assert_eq!(reviewed.model, "off");
        assert_eq!(reviewed.clips.len(), 1);
        assert_eq!(reviewer.calls, 0);
    }

    #[test]
    fn ranking_keeps_vetoes_and_rewrites_reasons() {
        let mut reviewer = FixtureReviewer {
            reply: reply(vec![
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
            ]),
            calls: 0,
        };
        let reviewed = review_candidates(
            vec![clip(0, 5, "first"), clip(10, 15, "second")],
            &[],
            &options("p", 1),
            &mut reviewer,
            None,
            false,
            "fixture",
        )
        .expect("a review");
        assert!(reviewed.reviewed);
        assert_eq!(reviewed.clips.len(), 1);
        assert_eq!(reviewed.clips[0].start, Seconds::from_integer(10));
        assert_eq!(reviewed.clips[0].reason, "the payoff");
        assert_eq!(reviewed.note, "ranked 2 -> 1");
    }

    #[test]
    fn unranked_candidates_are_kept_after_the_ranked_ones() {
        let mut reviewer = FixtureReviewer {
            reply: reply(vec![Verdict {
                id: "1".into(),
                keep: true,
                reason: "ok".into(),
            }]),
            calls: 0,
        };
        let reviewed = review_candidates(
            vec![clip(0, 5, "first"), clip(10, 15, "second")],
            &[],
            &options("p", 1),
            &mut reviewer,
            None,
            false,
            "fixture",
        )
        .expect("a review");
        assert_eq!(
            reviewed.clips.len(),
            2,
            "unranked clips are kept for backfill"
        );
        assert_eq!(reviewed.clips[0].start, Seconds::from_integer(10));
        assert_eq!(reviewed.clips[1].start, Seconds::from_integer(0));
    }

    #[test]
    fn vetoing_everything_falls_back_to_the_first_two() {
        let mut reviewer = FixtureReviewer {
            reply: reply(vec![
                Verdict {
                    id: "0".into(),
                    keep: false,
                    reason: "no".into(),
                },
                Verdict {
                    id: "1".into(),
                    keep: false,
                    reason: "no".into(),
                },
            ]),
            calls: 0,
        };
        let reviewed = review_candidates(
            vec![clip(0, 5, "a"), clip(10, 15, "b")],
            &[],
            &options("p", 1),
            &mut reviewer,
            None,
            false,
            "fixture",
        )
        .expect("a review");
        assert_eq!(
            reviewed.clips.len(),
            2,
            "the fallback keeps both local picks"
        );
        assert_eq!(reviewed.clips[0].start, Seconds::from_integer(0));
        assert_eq!(reviewed.clips[1].start, Seconds::from_integer(10));
    }

    #[test]
    fn a_cached_review_makes_no_second_call() {
        let dir = tempfile::tempdir().expect("temp dir");
        let store = ArtifactStore::open(dir.path()).expect("a store");
        let mut reviewer = FixtureReviewer {
            reply: reply(vec![Verdict {
                id: "0".into(),
                keep: true,
                reason: "ok".into(),
            }]),
            calls: 0,
        };
        let clips = vec![clip(0, 5, "a"), clip(10, 15, "b")];
        let first = review_candidates(
            clips.clone(),
            &[],
            &options("p", 1),
            &mut reviewer,
            Some(&store),
            true,
            "fixture",
        )
        .expect("a review");
        let second = review_candidates(
            clips,
            &[],
            &options("p", 1),
            &mut reviewer,
            Some(&store),
            true,
            "fixture",
        )
        .expect("a cached review");
        assert_eq!(first.clips, second.clips);
        assert_eq!(reviewer.calls, 1);
    }

    #[test]
    fn a_numeric_id_and_missing_keep_are_accepted() {
        let reply = parse_ranking(r#"{"ranking":[{"id":0,"reason":"ok"}]}"#).expect("a reply");
        assert_eq!(reply.ranking[0].id, "0");
        assert!(reply.ranking[0].keep);
    }

    #[test]
    fn a_missing_id_skips_only_that_verdict() {
        let reply =
            parse_ranking(r#"{"ranking":[{"keep":true},{"id":1,"keep":false,"reason":"no"}]}"#)
                .expect("the valid verdict still parses");
        assert_eq!(reply.ranking[0].id, "");
        assert_eq!(reply.ranking[1].id, "1");
    }

    #[test]
    fn an_empty_or_invalid_ranking_is_an_error() {
        assert!(parse_ranking(r#"{"clips":[]}"#).is_err());
        assert!(parse_ranking(r#"{"ranking":[]}"#).is_err());
    }

    #[test]
    fn a_null_id_skips_only_that_verdict() {
        let reply = parse_ranking(
            r#"{"ranking":[{"id":null,"keep":true},{"id":1,"keep":false,"reason":"no"}]}"#,
        )
        .expect("the valid verdict still parses");
        assert_eq!(reply.ranking[0].id, "");
        assert_eq!(reply.ranking[1].id, "1");
    }

    #[test]
    fn an_invalid_ranking_is_not_cached() {
        let dir = tempfile::tempdir().expect("temp dir");
        let store = ArtifactStore::open(dir.path()).expect("a store");
        let mut reviewer = FixtureReviewer {
            reply: reply(vec![Verdict {
                id: "99".into(),
                keep: true,
                reason: "wrong pool".into(),
            }]),
            calls: 0,
        };
        for _ in 0..2 {
            let error = review_candidates(
                vec![clip(0, 5, "a"), clip(10, 15, "b")],
                &[],
                &options("p", 1),
                &mut reviewer,
                Some(&store),
                true,
                "fixture",
            )
            .expect_err("an out-of-range ranking must not be a no-op");
            assert!(error.to_string().contains("named no candidate"), "{error}");
        }
        assert_eq!(
            reviewer.calls, 2,
            "a semantically bad reply must not poison the cache"
        );
    }

    #[test]
    fn a_ranking_that_names_no_pool_candidate_is_an_error() {
        let mut reviewer = FixtureReviewer {
            reply: reply(vec![Verdict {
                id: "99".into(),
                keep: true,
                reason: "wrong pool".into(),
            }]),
            calls: 0,
        };
        let error = review_candidates(
            vec![clip(0, 5, "a"), clip(10, 15, "b")],
            &[],
            &options("p", 1),
            &mut reviewer,
            None,
            false,
            "fixture",
        )
        .expect_err("an out-of-range ranking must not be a no-op");
        assert!(error.to_string().contains("named no candidate"), "{error}");
    }

    #[test]
    fn a_pool_over_thirty_drops_the_unseen_tail_and_reports_the_total() {
        let clips = (0..31)
            .map(|index| clip(index * 10, index * 10 + 5, "x"))
            .collect::<Vec<_>>();
        let mut reviewer = FixtureReviewer {
            reply: reply(vec![Verdict {
                id: "0".into(),
                keep: true,
                reason: "ok".into(),
            }]),
            calls: 0,
        };
        let reviewed = review_candidates(
            clips,
            &[],
            &options("p", 2),
            &mut reviewer,
            None,
            false,
            "fixture",
        )
        .expect("a review");
        assert_eq!(
            reviewed.clips.len(),
            30,
            "only the reviewed 30 are eligible"
        );
        assert!(
            reviewed
                .clips
                .iter()
                .all(|clip| clip.start < Seconds::from_integer(300)),
            "the unseen 31st candidate must not fill the cap: {:?}",
            reviewed.clips
        );
        assert_eq!(reviewed.note, "ranked 31 -> 30");
    }

    #[test]
    fn a_zero_cap_does_not_call_the_reviewer() {
        let mut reviewer = FixtureReviewer {
            reply: reply(vec![Verdict {
                id: "0".into(),
                keep: true,
                reason: "ok".into(),
            }]),
            calls: 0,
        };
        let reviewed = review_candidates(
            vec![clip(0, 5, "a")],
            &[],
            &options("p", 0),
            &mut reviewer,
            None,
            false,
            "fixture",
        )
        .expect("a selection");
        assert!(!reviewed.reviewed);
        assert!(reviewed.clips.is_empty(), "a zero cap yields no clips");
        assert_eq!(reviewer.calls, 0);
    }

    #[cfg(unix)]
    #[test]
    fn the_live_reviewer_pins_general_and_a_terminator() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("temp dir");
        let bin = dir.path().join("opencode.sh");
        std::fs::write(
            &bin,
            "#!/bin/sh\n\
             [ \"$2\" = --format ] && [ \"$3\" = json ] || exit 3\n\
             [ \"$8\" = --agent ] && [ \"$9\" = general ] || exit 4\n\
             [ \"${10}\" = -- ] && [ \"${11}\" = --ask ] || exit 5\n\
             printf '%s\\n' '{\"type\":\"text\",\"part\":{\"text\":\"{\\\"ranking\\\":[{\\\"id\\\":\\\"0\\\",\\\"keep\\\":true,\\\"reason\\\":\\\"ok\\\"}]}\"}}'\n",
        )
        .expect("script");
        let mut permissions = std::fs::metadata(&bin).expect("stat").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&bin, permissions).expect("chmod");
        let mut reviewer =
            OpencodeReviewer::new(Some("test/model".into()), Duration::from_secs(10));
        reviewer.bin = bin;
        let reply = reviewer
            .review(&ReviewRequest {
                ask: "--ask".into(),
            })
            .expect("review");
        assert_eq!(reply.ranking.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_default_reviewer_without_a_model_pins_general() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("temp dir");
        let bin = dir.path().join("opencode.sh");
        std::fs::write(
            &bin,
            "#!/bin/sh\n\
             [ \"$6\" = --agent ] && [ \"$7\" = general ] || exit 3\n\
             [ \"$8\" = -- ] && [ \"$9\" = --ask ] || exit 4\n\
             printf '%s\\n' '{\"type\":\"text\",\"part\":{\"text\":\"{\\\"ranking\\\":[{\\\"id\\\":\\\"0\\\",\\\"keep\\\":true}]}\"}}'\n",
        )
        .expect("script");
        let mut permissions = std::fs::metadata(&bin).expect("stat").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&bin, permissions).expect("chmod");
        let mut reviewer = OpencodeReviewer::new(None, Duration::from_secs(10));
        reviewer.bin = bin;
        let reply = reviewer
            .review(&ReviewRequest {
                ask: "--ask".into(),
            })
            .expect("review");
        assert_eq!(reply.ranking.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_custom_reviewer_agent_is_passed() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("temp dir");
        let bin = dir.path().join("opencode.sh");
        std::fs::write(
            &bin,
            "#!/bin/sh\n\
             [ \"$8\" = --agent ] && [ \"$9\" = build ] || exit 3\n\
             printf '%s\\n' '{\"type\":\"text\",\"part\":{\"text\":\"{\\\"ranking\\\":[{\\\"id\\\":\\\"0\\\",\\\"keep\\\":true}]}\"}}'\n",
        )
        .expect("script");
        let mut permissions = std::fs::metadata(&bin).expect("stat").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&bin, permissions).expect("chmod");
        let mut reviewer =
            OpencodeReviewer::new(Some("test/model".into()), Duration::from_secs(10));
        reviewer.bin = bin;
        reviewer.agent = "build".into();
        let reply = reviewer
            .review(&ReviewRequest { ask: "ask".into() })
            .expect("review");
        assert_eq!(reply.ranking.len(), 1);
    }
}
