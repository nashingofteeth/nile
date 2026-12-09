//! Drive the per-item step judge over cached transcript excerpts.
//!
//! One prompt per item uses every take's excerpts, so a step shown in any take
//! is covered. Answers are cached by prompt hash and sanitized/grounded against
//! the same transcript before they reach coverage.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;

use serde::{Deserialize, Serialize};

use crate::classify::Evidence;
use crate::error::CourseError;
use crate::excerpts::{ExcerptOptions, TranscriptLine, build_excerpts, build_step_prompt};
use crate::map_run::{CacheEntry, cache_path, prompt_hash, read_cache, write_cache};
use crate::miner::{MapReply, Miner};
use crate::outline::OutlineItem;
use crate::steps::{scope_for, steps_for};
use crate::verdicts::{RawVerdict, Verdict, sanitize_steps};

/// One failed item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepFailure {
    /// Outline id.
    pub item: String,
    /// Transport or parse error.
    pub error: String,
}

/// How to run the step judge.
#[derive(Debug, Clone)]
pub struct StepOptions {
    /// Cache directory.
    pub cache: PathBuf,
    /// Ignore existing entries.
    pub no_cache: bool,
    /// Size the job without calling the model.
    pub dry_run: bool,
    /// Optional model label for cache provenance.
    pub model: Option<String>,
    /// Excerpt character budget.
    pub max_chars: usize,
    /// Optional coverage subset; indices stay in the full outline.
    pub selected: Option<BTreeSet<String>>,
    /// Model calls in flight (1 is sequential).
    pub concurrency: usize,
}

/// The step-pass result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepOutcome {
    /// Sanitized verdicts per item.
    pub verdicts: BTreeMap<String, Vec<Verdict>>,
    /// Failed items.
    pub errors: Vec<StepFailure>,
    /// Cache hits.
    pub cached: usize,
    /// Prompts attempted.
    pub prompts: usize,
    /// Excerpt characters sent.
    pub chars: usize,
    /// Items whose excerpts were truncated.
    pub truncated: usize,
    /// Non-fatal cache problems.
    pub warnings: Vec<String>,
    /// Whether no model was called.
    pub dry_run: bool,
}

/// Run the step judge for every item with excerpts.
pub fn run_steps(
    items: &[OutlineItem],
    evidence: &BTreeMap<String, Evidence>,
    segments: &BTreeMap<String, Vec<TranscriptLine>>,
    options: &StepOptions,
    miner: &mut dyn Miner,
) -> Result<StepOutcome, CourseError> {
    let mut prefetched = prefetch(items, evidence, segments, options, miner)?;
    let mut verdicts = BTreeMap::new();
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let mut cached = 0;
    let mut prompts = 0;
    let mut chars = 0;
    let mut truncated = 0;
    for (item_index, item) in items.iter().enumerate() {
        if let Some(selected) = &options.selected
            && !selected.contains(&item.id)
        {
            continue;
        }
        let steps = steps_for(item);
        let evidence = evidence.get(&item.id).cloned().unwrap_or_default();
        let excerpts = build_excerpts(
            &evidence.hits,
            &steps,
            segments,
            ExcerptOptions {
                max_chars: options.max_chars,
                ..ExcerptOptions::default()
            },
        );
        if excerpts.text.is_empty() {
            verdicts.insert(item.id.clone(), sanitize_steps(&[], &steps, segments));
            continue;
        }
        prompts += 1;
        chars += excerpts.chars;
        if excerpts.truncated {
            truncated += 1;
        }
        if options.dry_run {
            continue;
        }
        let prompt = build_step_prompt(item, &steps, &excerpts.text, scope_for(item).as_deref());
        let hash = prompt_hash(&prompt);
        let path = cache_path(&options.cache, &item.id, hash);
        let (reply, from_cache) = if !options.no_cache
            && let Some(entry) =
                read_cache(&path, hash).filter(|entry| is_step_answer(&entry.answer))
        {
            cached += 1;
            (
                MapReply {
                    answer: entry.answer,
                    model: entry.model,
                    cost: entry.cost,
                    tokens: entry.tokens,
                },
                true,
            )
        } else {
            let index = item_index;
            let title = format!("nile course steps {}", item.id);
            match prefetched.remove(&index) {
                Some(Ok(reply)) => (reply, false),
                Some(Err(_)) => {
                    // One sequential retry after a concurrent failure.
                    let delay = miner.retry_delay();
                    if !delay.is_zero() {
                        std::thread::sleep(delay);
                    }
                    match miner.map(&prompt, &title, index) {
                        Ok(reply) => (reply, false),
                        Err(error) => {
                            errors.push(StepFailure {
                                item: item.id.clone(),
                                error: error.to_string(),
                            });
                            (
                                MapReply {
                                    answer: serde_json::Value::Null,
                                    ..MapReply::default()
                                },
                                false,
                            )
                        }
                    }
                }
                None => {
                    let mut attempt = 0;
                    loop {
                        attempt += 1;
                        match miner.map(&prompt, &title, index) {
                            Ok(reply) => break (reply, false),
                            Err(error) if attempt == 1 => {
                                let _ = error;
                                let delay = miner.retry_delay();
                                if !delay.is_zero() {
                                    std::thread::sleep(delay);
                                }
                            }
                            Err(error) => {
                                errors.push(StepFailure {
                                    item: item.id.clone(),
                                    error: error.to_string(),
                                });
                                break (
                                    MapReply {
                                        answer: serde_json::Value::Null,
                                        ..MapReply::default()
                                    },
                                    false,
                                );
                            }
                        }
                    }
                }
            }
        };
        let answer = reply.answer;
        if answer.is_null() {
            continue;
        }
        let raw = match raw_steps(&answer, &item.id) {
            Ok(raw) => raw,
            Err(error) => {
                errors.push(StepFailure {
                    item: item.id.clone(),
                    error: error.to_string(),
                });
                continue;
            }
        };
        if !from_cache && !options.no_cache {
            let entry = CacheEntry {
                prompt_hash: hash,
                model: if reply.model.is_empty() {
                    options.model.clone().unwrap_or_default()
                } else {
                    reply.model.clone()
                },
                cost: reply.cost,
                tokens: reply.tokens,
                chars: excerpts.chars,
                truncated: excerpts.truncated,
                answer: answer.clone(),
            };
            if let Err(error) = write_cache(&path, &entry) {
                warnings.push(format!("cache not written: {error}"));
            }
        }
        verdicts.insert(item.id.clone(), sanitize_steps(&raw, &steps, segments));
    }
    Ok(StepOutcome {
        verdicts,
        errors,
        cached,
        prompts,
        chars,
        truncated,
        warnings,
        dry_run: options.dry_run,
    })
}

/// Answer the uncached items concurrently, preserving item indices.
fn prefetch(
    items: &[OutlineItem],
    evidence: &BTreeMap<String, Evidence>,
    segments: &BTreeMap<String, Vec<TranscriptLine>>,
    options: &StepOptions,
    miner: &mut dyn Miner,
) -> Result<BTreeMap<usize, Result<MapReply, String>>, CourseError> {
    if options.concurrency <= 1 || options.dry_run {
        return Ok(BTreeMap::new());
    }
    let mut jobs: Vec<(usize, String, String)> = Vec::new();
    for (index, item) in items.iter().enumerate() {
        if let Some(selected) = &options.selected
            && !selected.contains(&item.id)
        {
            continue;
        }
        let steps = steps_for(item);
        let evidence = evidence.get(&item.id).cloned().unwrap_or_default();
        let excerpts = build_excerpts(
            &evidence.hits,
            &steps,
            segments,
            ExcerptOptions {
                max_chars: options.max_chars,
                ..ExcerptOptions::default()
            },
        );
        if excerpts.text.is_empty() {
            continue;
        }
        let prompt = build_step_prompt(item, &steps, &excerpts.text, scope_for(item).as_deref());
        let hash = prompt_hash(&prompt);
        let path = cache_path(&options.cache, &item.id, hash);
        if !options.no_cache
            && read_cache(&path, hash)
                .filter(|entry| is_step_answer(&entry.answer))
                .is_some()
        {
            continue;
        }
        jobs.push((index, prompt, format!("nile course steps {}", item.id)));
    }
    if jobs.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut workers: Vec<Box<dyn Miner + Send>> = (0..options.concurrency.min(jobs.len()))
        .filter_map(|_| miner.worker())
        .collect();
    if workers.is_empty() {
        return Ok(BTreeMap::new());
    }
    let next = AtomicUsize::new(0);
    let (sender, receiver) = mpsc::channel();
    let mut prefetched = BTreeMap::new();
    std::thread::scope(|scope| {
        for mut worker in workers.drain(..) {
            let sender = sender.clone();
            let jobs = &jobs;
            let next = &next;
            scope.spawn(move || {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(job) = jobs.get(index) else {
                        break;
                    };
                    let result = worker
                        .map(&job.1, &job.2, job.0)
                        .map_err(|error| error.to_string());
                    if sender.send((job.0, result)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(sender);
        for (index, result) in receiver {
            prefetched.insert(index, result);
        }
    });
    Ok(prefetched)
}

fn is_step_answer(value: &serde_json::Value) -> bool {
    value.get("steps").is_some_and(serde_json::Value::is_array)
}

fn raw_steps(answer: &serde_json::Value, item: &str) -> Result<Vec<RawVerdict>, CourseError> {
    let list = answer
        .get("steps")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| {
            CourseError::Mining(format!("{item}: the step answer has no steps array"))
        })?;
    let objects: Vec<serde_json::Value> = list
        .iter()
        .filter(|step| step.is_object())
        .cloned()
        .collect();
    serde_json::from_value(serde_json::Value::Array(objects))
        .map_err(|error| CourseError::Mining(format!("{item}: steps did not parse: {error}")))
}

#[cfg(test)]
#[path = "step_run_tests.rs"]
mod tests;
