//! Validate and merge the outline-mapping model's output.
//!
//! The model is a candidate generator: every hit must name a known item,
//! carry a real quote and plausible absolute times inside its chunk. Hits that
//! overlap for one item (the chunker's look-back) are deduped by hit rank and
//! capped by relevance, then presented chronologically. Signals are deduped
//! across overlapping chunks.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::classify::{Evidence, Signal};
use crate::excerpts::{Hit, to_fixed, utf16_len};
use crate::map::Chunk;
use crate::outline::{OutlineItem, has_strong_keyword, strong_keywords};

/// Kinds a hit may claim.
pub const HIT_KINDS: [&str; 5] = ["teach", "demo", "mention", "flub", "pickup-signal"];
/// Clarity values a hit may claim.
const CLARITIES: [&str; 3] = ["clear", "unclear", "contradictory"];
/// Signal types the mapper may emit.
const SIGNAL_TYPES: [&str; 6] = [
    "pickup",
    "retake",
    "audio",
    "flub",
    "blocked",
    "missing-step",
];

/// One validated hit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MappedHit {
    /// Outline item id.
    pub item: String,
    /// Shoot/group name.
    pub shoot: String,
    /// Chunk that produced the hit.
    #[serde(default)]
    pub chunk: Option<usize>,
    /// Absolute start seconds (2 decimals).
    pub start: f64,
    /// Absolute end seconds (2 decimals).
    pub end: f64,
    /// Verbatim quote.
    pub quote: String,
    /// Confidence (0..1).
    pub confidence: f64,
    /// `teach`, `demo`, `mention`, `flub` or `pickup-signal`.
    pub kind: String,
    /// `clear`, `unclear` or `contradictory`.
    #[serde(default)]
    pub clarity: Option<String>,
    /// One short note.
    pub note: String,
    /// Times were shifted from chunk-relative to absolute.
    #[serde(default, skip_serializing_if = "is_false")]
    pub time_shifted: bool,
}

/// One validated signal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MappedSignal {
    /// `pickup`, `retake`, `audio`, `flub`, `blocked` or `missing-step`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Shoot/group name.
    pub shoot: String,
    /// Chunk that produced the signal.
    #[serde(default)]
    pub chunk: Option<usize>,
    /// Absolute start seconds (2 decimals).
    pub start: f64,
    /// Absolute end seconds (2 decimals).
    pub end: f64,
    /// Verbatim quote.
    pub quote: String,
}

/// The chunk a raw answer belongs to.
#[derive(Debug, Clone, Copy)]
pub struct ChunkRef {
    /// Zero-based chunk index.
    pub index: usize,
    /// Chunk start seconds.
    pub start: f64,
    /// Chunk end seconds.
    pub end: f64,
}

impl From<&Chunk> for ChunkRef {
    fn from(chunk: &Chunk) -> Self {
        Self {
            index: chunk.index,
            start: chunk.start,
            end: chunk.end,
        }
    }
}

/// Why raw hits were dropped.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SanitizeStats {
    /// Hits dropped because the quote/note missed the item's strong terms.
    pub lexical: usize,
}

/// Normalize one raw hit list from a chunk.
pub fn sanitize_hits(
    raw: &Value,
    items: &[OutlineItem],
    shoot: &str,
    chunk: Option<ChunkRef>,
    duration: Option<f64>,
    stats: &mut SanitizeStats,
) -> Vec<MappedHit> {
    let list = list_field(raw, "hits");
    let starts: Vec<f64> = list
        .iter()
        .filter_map(|hit| number(hit.get("start")))
        .collect();
    let offset = match chunk {
        Some(chunk) if chunk.start > 60.0 && !starts.is_empty() => {
            let mut sorted = starts.clone();
            sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
            let median = sorted[sorted.len() / 2];
            if median < chunk.start * 0.5 {
                chunk.start
            } else {
                0.0
            }
        }
        _ => 0.0,
    };
    let mut out = Vec::new();
    for hit in list {
        let Some(item) = hit.get("item").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        if item.is_empty() || !items.iter().any(|known| known.id == item) {
            continue;
        }
        let Some(mut start) = number(hit.get("start")) else {
            continue;
        };
        let Some(mut end) = number(hit.get("end")) else {
            continue;
        };
        start += offset;
        end += offset;
        if let Some(duration) = duration.filter(|value| value.is_finite()) {
            start = start.max(0.0).min(duration);
            end = end.max(0.0).min(duration);
        }
        if end <= start + 0.2 {
            continue;
        }
        if let Some(chunk) = chunk
            && (end < chunk.start - 30.0 || start > chunk.end + 30.0)
        {
            continue;
        }
        let quote = collapse(&text(hit.get("quote")));
        if quote.is_empty() {
            continue;
        }
        let note = truncate_utf16(text(hit.get("note")).trim(), 500);
        let strong: Vec<String> = strong_keywords(item)
            .iter()
            .map(|keyword| (*keyword).to_string())
            .collect();
        // Ground against the full quote, then truncate the stored copy.
        if !strong.is_empty() && !has_strong_keyword(&format!("{quote} {note}"), &strong) {
            stats.lexical += 1;
            continue;
        }
        let quote = truncate_utf16(&quote, 400);
        let kind_raw = text(hit.get("kind")).to_lowercase();
        let default_kind = if kind_raw.is_empty() {
            "teach"
        } else {
            &kind_raw
        };
        let mut kind = HIT_KINDS
            .iter()
            .find(|kind| default_kind.contains(kind.split('-').next().unwrap_or(kind)))
            .copied()
            .unwrap_or("teach");
        if kind != "flub" && kind != "pickup-signal" && looks_like_direction(&quote) {
            kind = "pickup-signal";
        }
        let clarity_raw = text(hit.get("clarity")).to_lowercase();
        out.push(MappedHit {
            item: item.to_string(),
            shoot: shoot.to_string(),
            chunk: chunk.map(|chunk| chunk.index),
            start: rounded(start),
            end: rounded(end),
            quote,
            confidence: clamp01(number(hit.get("confidence"))),
            kind: kind.to_string(),
            clarity: CLARITIES
                .contains(&clarity_raw.as_str())
                .then_some(clarity_raw),
            note,
            time_shifted: offset != 0.0,
        });
    }
    out
}

/// Display/selection priority for a hit.
pub fn hit_rank(hit: &MappedHit) -> f64 {
    let kind = match hit.kind.as_str() {
        "demo" => 4.0,
        "teach" => 3.0,
        "mention" => 2.0,
        "flub" => 1.0,
        "pickup-signal" => 0.0,
        _ => 1.0,
    };
    kind * 100.0
        + if hit.confidence.is_finite() {
            hit.confidence
        } else {
            0.0
        }
}

/// Per-item dedupe and cap, by relevance then chronological order.
pub fn merge_hits(hits: &[MappedHit], cap_per_item: usize) -> BTreeMap<String, Vec<MappedHit>> {
    let mut by_item: BTreeMap<String, Vec<MappedHit>> = BTreeMap::new();
    for hit in hits {
        if hit.item.is_empty() {
            continue;
        }
        by_item
            .entry(hit.item.clone())
            .or_default()
            .push(hit.clone());
    }
    let mut out = BTreeMap::new();
    for (item, mut arr) in by_item {
        sort_relevance(&mut arr);
        let mut kept: Vec<MappedHit> = Vec::new();
        for hit in arr {
            let overlaps = kept.iter().any(|kept| {
                kept.shoot == hit.shoot && kept.start < hit.end - 0.4 && hit.start < kept.end - 0.4
            });
            if !overlaps {
                kept.push(hit);
            }
        }
        sort_relevance(&mut kept);
        kept.truncate(cap_per_item);
        kept.sort_by(|a, b| {
            shoot_cmp(&a.shoot, &b.shoot)
                .then_with(|| a.start.partial_cmp(&b.start).unwrap_or(Ordering::Equal))
        });
        out.insert(item, kept);
    }
    out
}

/// Normalize one raw signal list from a chunk.
pub fn sanitize_signals(
    raw: &Value,
    shoot: &str,
    chunk: Option<ChunkRef>,
    duration: Option<f64>,
) -> Vec<MappedSignal> {
    let mut out = Vec::new();
    for signal in list_field(raw, "signals") {
        let type_raw = text(signal.get("type")).to_lowercase();
        let kind = SIGNAL_TYPES
            .iter()
            .find(|kind| type_raw.contains(*kind))
            .copied()
            .unwrap_or("pickup");
        let Some(mut start) = number(signal.get("start")) else {
            continue;
        };
        let mut end = match number(signal.get("end")) {
            Some(end) if end > start => end,
            _ => start + 1.0,
        };
        if let Some(duration) = duration.filter(|value| value.is_finite()) {
            start = start.max(0.0).min(duration);
            end = end.max(0.0).min(duration);
        }
        if end <= start {
            continue;
        }
        let quote = collapse(&text(signal.get("quote")));
        if quote.is_empty() {
            continue;
        }
        out.push(MappedSignal {
            kind: kind.to_string(),
            shoot: shoot.to_string(),
            chunk: chunk.map(|chunk| chunk.index),
            start: rounded(start),
            end: rounded(end),
            quote: truncate_utf16(&quote, 400),
        });
    }
    out
}

/// Dedupe signals from overlapping chunks, keeping the first occurrence.
pub fn merge_signals(signals: &[MappedSignal], cap: usize) -> Vec<MappedSignal> {
    let mut sorted = signals.to_vec();
    sorted.sort_by(|a, b| {
        shoot_cmp(&a.shoot, &b.shoot)
            .then_with(|| a.start.partial_cmp(&b.start).unwrap_or(Ordering::Equal))
    });
    let mut out: Vec<MappedSignal> = Vec::new();
    for signal in sorted {
        let duplicate = out.iter().any(|kept| {
            kept.kind == signal.kind
                && kept.shoot == signal.shoot
                && (kept.start - signal.start).abs() <= 2.0
                && kept.quote == signal.quote
        });
        if !duplicate {
            out.push(signal);
        }
    }
    out.truncate(cap);
    out
}

/// Assemble one item's classification evidence from the merged map output.
///
/// Hits are per item. Signals are global, so only those overlapping one of the
/// item's hits (same shoot, within 5 s) are attached; a missing-step note near
/// a take can then make that item partial.
pub fn build_evidence(
    items: &[OutlineItem],
    hits_by_item: &BTreeMap<String, Vec<MappedHit>>,
    signals: &[MappedSignal],
) -> BTreeMap<String, Evidence> {
    let mut out = BTreeMap::new();
    for item in items {
        let hits = hits_by_item.get(&item.id).cloned().unwrap_or_default();
        let near: Vec<Signal> = near_signals(&hits, signals)
            .iter()
            .map(evidence_signal)
            .collect();
        let notes = hits
            .iter()
            .filter(|hit| !hit.note.is_empty())
            .map(|hit| hit.note.clone())
            .collect();
        out.insert(
            item.id.clone(),
            Evidence {
                hits: hits.iter().map(evidence_hit).collect(),
                signals: near,
                notes,
            },
        );
    }
    out
}

/// Compare shoot ids like the reference `localeCompare`: primary letters are
/// case-insensitive, then lowercase sorts before uppercase.
pub(crate) fn shoot_cmp(a: &str, b: &str) -> Ordering {
    let mut left = a.chars();
    let mut right = b.chars();
    loop {
        match (left.next(), right.next()) {
            (Some(x), Some(y)) => {
                let lx = x.to_lowercase().next().unwrap_or(x);
                let ly = y.to_lowercase().next().unwrap_or(y);
                let primary = lx.cmp(&ly);
                if primary != Ordering::Equal {
                    return primary;
                }
                let case = case_rank(x).cmp(&case_rank(y));
                if case != Ordering::Equal {
                    return case;
                }
                if x != y {
                    return x.cmp(&y);
                }
            }
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (None, None) => return Ordering::Equal,
        }
    }
}

fn case_rank(character: char) -> u8 {
    if character.is_lowercase() {
        0
    } else if character.is_uppercase() {
        1
    } else {
        2
    }
}

/// Signals that overlap one of an item's hits (same shoot, within 5 s).
pub fn near_signals(hits: &[MappedHit], signals: &[MappedSignal]) -> Vec<MappedSignal> {
    signals
        .iter()
        .filter(|signal| {
            hits.iter().any(|hit| {
                hit.shoot == signal.shoot
                    && signal.start <= hit.end + 5.0
                    && hit.start <= signal.end + 5.0
            })
        })
        .cloned()
        .collect()
}

fn evidence_hit(hit: &MappedHit) -> Hit {
    let mut extra = BTreeMap::new();
    if let Some(chunk) = hit.chunk {
        extra.insert("chunk".into(), Value::from(chunk));
    }
    if hit.time_shifted {
        extra.insert("timeShifted".into(), Value::Bool(true));
    }
    Hit {
        shoot: hit.shoot.clone(),
        start: hit.start,
        end: Some(hit.end),
        kind: Some(hit.kind.clone()),
        confidence: Some(hit.confidence),
        item: Some(hit.item.clone()),
        clarity: hit.clarity.clone(),
        quote: Some(hit.quote.clone()),
        note: (!hit.note.is_empty()).then(|| hit.note.clone()),
        extra,
    }
}

fn evidence_signal(signal: &MappedSignal) -> Signal {
    let mut extra = BTreeMap::new();
    if let Some(chunk) = signal.chunk {
        extra.insert("chunk".into(), Value::from(chunk));
    }
    Signal {
        kind: signal.kind.clone(),
        shoot: Some(signal.shoot.clone()),
        start: Some(signal.start),
        end: Some(signal.end),
        quote: Some(signal.quote.clone()),
        confidence: None,
        extra,
    }
}

/// The hit that best represents an item.
pub fn best_hit(hits: &[MappedHit]) -> Option<&MappedHit> {
    hits.iter().max_by(|a, b| {
        hit_rank(a)
            .partial_cmp(&hit_rank(b))
            .unwrap_or(Ordering::Equal)
            .then_with(|| b.start.partial_cmp(&a.start).unwrap_or(Ordering::Equal))
    })
}

/// Whether a quote is crew direction rather than teaching evidence.
pub fn looks_like_direction(text: &str) -> bool {
    let text = text.to_lowercase();
    [
        "can we also get",
        "can we also do",
        "can we also show",
        "can we also shoot",
        "can we also grab",
        "can we get",
        "can we do",
        "can we show",
        "can we shoot",
        "can we grab",
        "could we get",
        "could we do",
        "could we show",
        "give me a",
        "b-roll",
        "one more time",
        "say that again",
        "start over",
        "start from the top",
        "from the top",
        "should i say",
        "do you want me to",
        "can you show",
        "can you do",
        "can you say",
        "can you pull",
        "can you hold",
        "can you grab",
        "rolling",
        "are we ready",
        "are we rolling",
    ]
    .iter()
    .any(|phrase| contains_phrase(&text, phrase))
}

fn list_field<'a>(raw: &'a Value, key: &str) -> Vec<&'a Value> {
    raw.as_array()
        .or_else(|| raw.get(key).and_then(Value::as_array))
        .map(|list| list.iter().collect())
        .unwrap_or_default()
}

fn sort_relevance(hits: &mut [MappedHit]) {
    hits.sort_by(|a, b| {
        hit_rank(b)
            .partial_cmp(&hit_rank(a))
            .unwrap_or(Ordering::Equal)
            .then_with(|| a.start.partial_cmp(&b.start).unwrap_or(Ordering::Equal))
    });
}

fn number(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Null => Some(0.0),
        Value::Number(number) => number.as_f64(),
        Value::String(text) => {
            let text = text.trim();
            if text.is_empty() {
                Some(0.0)
            } else {
                text.parse::<f64>().ok().filter(|value| value.is_finite())
            }
        }
        Value::Bool(flag) => Some(if *flag { 1.0 } else { 0.0 }),
        _ => None,
    }
}

fn text(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
    }
}

fn rounded(value: f64) -> f64 {
    to_fixed(value, 2).parse().unwrap_or(value)
}

fn clamp01(value: Option<f64>) -> f64 {
    match value.filter(|value| value.is_finite()) {
        Some(value) => value.clamp(0.0, 1.0),
        None => 0.5,
    }
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_utf16(text: &str, max: usize) -> String {
    if utf16_len(text) <= max {
        return text.to_string();
    }
    let mut used = 0;
    text.chars()
        .take_while(|character| {
            let width = character.len_utf16();
            if used + width > max {
                return false;
            }
            used += width;
            true
        })
        .collect()
}

fn contains_phrase(text: &str, phrase: &str) -> bool {
    text.match_indices(phrase).any(|(index, matched)| {
        let before = text[..index].chars().next_back();
        let after = text[index + matched.len()..].chars().next();
        !before.is_some_and(is_word) && !after.is_some_and(is_word)
    })
}

fn is_word(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '_'
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[cfg(test)]
#[path = "merge_tests.rs"]
mod tests;
