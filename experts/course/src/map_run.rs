//! Drive the outline-mapping model over one shoot's transcript.
//!
//! Chunks are built locally, each prompt is answered once and cached by prompt
//! hash, and every answer goes through the same sanitizer/merger as a prepared
//! answer file. A failed chunk is recorded, not allowed to hide the others.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;

use serde::{Deserialize, Serialize};

use crate::error::CourseError;
use crate::excerpts::{TranscriptLine, utf16_len};
use crate::map::{build_map_prompt, chunk_transcript};
use crate::merge::{
    ChunkRef, MappedHit, MappedSignal, SanitizeStats, merge_hits, merge_signals, sanitize_hits,
    sanitize_signals,
};
use crate::miner::{MapReply, Miner};
use crate::outline::OutlineItem;

/// One failed chunk.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MapFailure {
    /// Zero-based chunk.
    pub chunk: usize,
    /// Transport or parse error.
    pub error: String,
}

/// How to run the map.
#[derive(Debug, Clone)]
pub struct MapOptions {
    /// Shoot/group name.
    pub shoot: String,
    /// Media duration, for timestamp clamping.
    pub duration: Option<f64>,
    /// Chunk character budget.
    pub max_chars: usize,
    /// Overlap segments.
    pub overlap: usize,
    /// Hits kept per item.
    pub cap: usize,
    /// Signals kept.
    pub signal_cap: usize,
    /// Cache directory.
    pub cache: PathBuf,
    /// Ignore existing cache entries.
    pub no_cache: bool,
    /// Size the job without calling the model.
    pub dry_run: bool,
    /// Optional model label for cache provenance.
    pub model: Option<String>,
    /// Model calls in flight (1 is sequential).
    pub concurrency: usize,
}

/// The merged mapping result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MapOutcome {
    /// Chunks considered.
    pub chunks: usize,
    /// Prompt characters across chunks.
    pub chars: usize,
    /// Cache hits.
    pub cached: usize,
    /// Failed chunks.
    pub errors: Vec<MapFailure>,
    /// Merged hits per item.
    pub hits: BTreeMap<String, Vec<MappedHit>>,
    /// Merged signals.
    pub signals: Vec<MappedSignal>,
    /// Sanitizer counters.
    pub stats: SanitizeStats,
    /// Whether no model was called.
    pub dry_run: bool,
    /// Non-fatal cache problems.
    pub warnings: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct CacheEntry {
    pub(crate) prompt_hash: u64,
    #[serde(default)]
    pub(crate) model: String,
    #[serde(default)]
    pub(crate) cost: Option<f64>,
    #[serde(default)]
    pub(crate) tokens: Option<u64>,
    #[serde(default)]
    pub(crate) chars: usize,
    #[serde(default)]
    pub(crate) truncated: bool,
    pub(crate) answer: serde_json::Value,
}

/// Run the map over one shoot.
pub fn run_map(
    items: &[OutlineItem],
    segments: &[TranscriptLine],
    options: &MapOptions,
    miner: &mut dyn Miner,
) -> Result<MapOutcome, CourseError> {
    let chunks = chunk_transcript(segments, options.max_chars, options.overlap);
    let chars: usize = chunks.iter().map(|chunk| utf16_len(&chunk.text)).sum();
    if options.dry_run {
        return Ok(MapOutcome {
            chunks: chunks.len(),
            chars,
            cached: 0,
            errors: Vec::new(),
            hits: BTreeMap::new(),
            signals: Vec::new(),
            stats: SanitizeStats::default(),
            dry_run: true,
            warnings: Vec::new(),
        });
    }
    let mut prefetched = prefetch(&chunks, items, options, miner)?;
    let mut hits = Vec::new();
    let mut signals = Vec::new();
    let mut stats = SanitizeStats::default();
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let mut cached = 0;
    let count = chunks.len();
    for chunk in &chunks {
        let prompt = build_map_prompt(items, chunk, count, &options.shoot);
        let hash = prompt_hash(&prompt);
        let path = cache_path(&options.cache, &options.shoot, hash);
        let mut from_cache = false;
        let cached_entry = if options.no_cache {
            None
        } else {
            read_cache(&path, hash)
                .filter(|entry| is_map_answer(&entry.answer))
                .or_else(|| {
                    read_cache(
                        &legacy_cache_path(&options.cache, &options.shoot, chunk.index, hash),
                        hash,
                    )
                    .filter(|entry| is_map_answer(&entry.answer))
                })
        };
        let reply = if let Some(entry) = cached_entry {
            cached += 1;
            from_cache = true;
            MapReply {
                answer: entry.answer,
                model: entry.model,
                cost: entry.cost,
                tokens: entry.tokens,
            }
        } else {
            let title = format!(
                "nile course map {} {}/{}",
                options.shoot,
                chunk.index + 1,
                count
            );
            match prefetched.remove(&chunk.index) {
                Some(Ok(reply)) => reply,
                Some(Err(_)) => {
                    // One sequential retry after a concurrent failure.
                    let delay = miner.retry_delay();
                    if !delay.is_zero() {
                        std::thread::sleep(delay);
                    }
                    match miner.map(&prompt, &title, chunk.index) {
                        Ok(reply) => reply,
                        Err(error) => {
                            errors.push(MapFailure {
                                chunk: chunk.index,
                                error: error.to_string(),
                            });
                            MapReply {
                                answer: serde_json::Value::Null,
                                ..MapReply::default()
                            }
                        }
                    }
                }
                None => {
                    let mut attempt = 0;
                    loop {
                        attempt += 1;
                        match miner.map(&prompt, &title, chunk.index) {
                            Ok(reply) => break reply,
                            Err(error) if attempt == 1 => {
                                let _ = error;
                                let delay = miner.retry_delay();
                                if !delay.is_zero() {
                                    std::thread::sleep(delay);
                                }
                            }
                            Err(error) => {
                                errors.push(MapFailure {
                                    chunk: chunk.index,
                                    error: error.to_string(),
                                });
                                break MapReply {
                                    answer: serde_json::Value::Null,
                                    ..MapReply::default()
                                };
                            }
                        }
                    }
                }
            }
        };
        if reply.answer.is_null() {
            continue;
        }
        if !is_map_answer(&reply.answer) {
            errors.push(MapFailure {
                chunk: chunk.index,
                error: "the mapping answer has no hits/signals".into(),
            });
            continue;
        }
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
                chars: 0,
                truncated: false,
                answer: reply.answer.clone(),
            };
            if let Err(error) = write_cache(&path, &entry) {
                warnings.push(format!("cache not written: {error}"));
            }
        }
        hits.extend(sanitize_hits(
            &reply.answer,
            items,
            &options.shoot,
            Some(ChunkRef::from(chunk)),
            options.duration,
            &mut stats,
        ));
        signals.extend(sanitize_signals(
            &reply.answer,
            &options.shoot,
            Some(ChunkRef::from(chunk)),
            options.duration,
        ));
    }
    Ok(MapOutcome {
        chunks: count,
        chars,
        cached,
        errors,
        hits: merge_hits(&hits, options.cap),
        signals: merge_signals(&signals, options.signal_cap),
        stats,
        dry_run: false,
        warnings,
    })
}

fn legacy_cache_path(dir: &Path, key: &str, index: usize, hash: u64) -> PathBuf {
    let safe: String = key
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect();
    dir.join(safe).join(format!("{index}-{hash:016x}.json"))
}

pub(crate) fn cache_path(dir: &Path, key: &str, hash: u64) -> PathBuf {
    let safe: String = key
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect();
    dir.join(safe).join(format!("{hash:016x}.json"))
}

pub(crate) fn read_cache(path: &Path, hash: u64) -> Option<CacheEntry> {
    let bytes = std::fs::read(path).ok()?;
    let entry: CacheEntry = serde_json::from_slice(&bytes).ok()?;
    (entry.prompt_hash == hash && is_model_answer(&entry.answer)).then_some(entry)
}

fn is_model_answer(value: &serde_json::Value) -> bool {
    value.is_object()
}

/// Answer the uncached chunks concurrently, preserving chunk indices.
fn prefetch(
    chunks: &[crate::map::Chunk],
    items: &[OutlineItem],
    options: &MapOptions,
    miner: &mut dyn Miner,
) -> Result<BTreeMap<usize, Result<MapReply, String>>, CourseError> {
    if options.concurrency <= 1 {
        return Ok(BTreeMap::new());
    }
    let count = chunks.len();
    let mut jobs: Vec<(usize, String, String)> = Vec::new();
    for chunk in chunks {
        let prompt = build_map_prompt(items, chunk, count, &options.shoot);
        let hash = prompt_hash(&prompt);
        let path = cache_path(&options.cache, &options.shoot, hash);
        let cached = if options.no_cache {
            None
        } else {
            read_cache(&path, hash)
                .filter(|entry| is_map_answer(&entry.answer))
                .or_else(|| {
                    read_cache(
                        &legacy_cache_path(&options.cache, &options.shoot, chunk.index, hash),
                        hash,
                    )
                    .filter(|entry| is_map_answer(&entry.answer))
                })
        };
        if cached.is_none() {
            jobs.push((
                chunk.index,
                prompt,
                format!(
                    "nile course map {} {}/{}",
                    options.shoot,
                    chunk.index + 1,
                    count
                ),
            ));
        }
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

fn is_map_answer(value: &serde_json::Value) -> bool {
    value.is_object()
        && (value.get("hits").is_some_and(serde_json::Value::is_array)
            || value
                .get("signals")
                .is_some_and(serde_json::Value::is_array))
}

pub(crate) fn write_cache(path: &Path, entry: &CacheEntry) -> Result<(), CourseError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| CourseError::io(parent, error))?;
    }
    let text = serde_json::to_string(entry).map_err(|error| CourseError::Json {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;
    std::fs::write(path, text).map_err(|error| CourseError::io(path, error))
}

pub(crate) fn prompt_hash(text: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x1000_0000_01b3);
    }
    hash
}

#[cfg(test)]
#[path = "map_run_tests.rs"]
mod tests;
