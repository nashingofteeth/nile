//! Transcript chunking and the outline-mapping prompt.
//!
//! Chunks break only at transcript segment boundaries and overlap by a couple
//! of segments, so a topic split across a boundary is still seen whole. The
//! model only tags evidence against the fixed outline; it never writes the
//! report. Everything here is deterministic.

use serde::{Deserialize, Serialize};

use crate::excerpts::{TranscriptLine, one_decimal, utf16_len};
use crate::outline::OutlineItem;

/// One chunk of transcript for the mapping model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chunk {
    /// Zero-based chunk index.
    pub index: usize,
    /// First segment index (inclusive).
    pub start_idx: usize,
    /// Last segment index (exclusive).
    pub end_idx: usize,
    /// Absolute start seconds.
    pub start: f64,
    /// Absolute end seconds.
    pub end: f64,
    /// UTF-16 length of `text`.
    pub chars: usize,
    /// Formatted transcript lines.
    pub text: String,
}

/// Format one transcript line like the reference.
pub fn transcript_line(line: &TranscriptLine) -> String {
    format!(
        "[{}-{}] {}",
        one_decimal(line.start),
        one_decimal(line.end),
        line.text.trim()
    )
}

/// Split a transcript into overlapping, segment-aligned chunks.
pub fn chunk_transcript(
    segments: &[TranscriptLine],
    max_chars: usize,
    overlap_segments: usize,
) -> Vec<Chunk> {
    let mut lines: Vec<&TranscriptLine> = segments
        .iter()
        .filter(|line| line.start.is_finite() && line.end.is_finite() && line.end > line.start)
        .collect();
    lines.sort_by(|a, b| {
        a.start
            .partial_cmp(&b.start)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    if lines.is_empty() {
        return Vec::new();
    }
    let mut chunks = Vec::new();
    let mut start = 0_usize;
    while start < lines.len() {
        let start_idx = start;
        let mut text = String::new();
        let mut end = start;
        while end < lines.len() {
            let line = transcript_line(lines[end]);
            let length = utf16_len(&line);
            let joined = utf16_len(&text) + usize::from(!text.is_empty()) + length;
            if end > start_idx && joined > max_chars {
                break;
            }
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&line);
            end += 1;
        }
        chunks.push(Chunk {
            index: chunks.len(),
            start_idx,
            end_idx: end,
            start: lines[start_idx].start,
            end: lines[end - 1].end,
            chars: utf16_len(&text),
            text,
        });
        if end >= lines.len() {
            break;
        }
        start = (start_idx + 1).max(end.saturating_sub(overlap_segments));
    }
    chunks
}

/// Build the fixed outline-mapping prompt for one chunk.
pub fn build_map_prompt(
    items: &[OutlineItem],
    chunk: &Chunk,
    chunk_count: usize,
    shoot: &str,
) -> String {
    let catalog = items
        .iter()
        .map(|item| format!("{} | {} | {}", item.id, item.title, item.expect))
        .collect::<Vec<_>>()
        .join("\n");
    [
        "Do not use any tools. Do not read, list, or search any files. Base your answer ONLY on the transcript chunk pasted below.".to_string(),
        format!("You are cataloguing a felt-crafts course recording against a fixed lesson outline. SHOOT: {shoot}."),
        String::new(),
        "OUTLINE ITEMS (id | title | expected demonstration):".into(),
        catalog,
        String::new(),
        "TASK: find every place in this chunk where an outline item is actually taught or demonstrated.".into(),
        "RULES:".into(),
        "- Only use ids from the list. Never invent an item.".into(),
        "- A hit means this chunk teaches or demonstrates the item, not a passing word. A single word like \"felt\" is not evidence of \"Types of felt\".".into(),
        "- Times are ABSOLUTE seconds from the recording start. The transcript lines are prefixed [start-end] with absolute seconds; use those numbers.".into(),
        "- kind: teach = verbal instruction; demo = hands-on demonstration happening; mention = passing reference only; flub = slip, self-correction, contradiction or mumble; pickup-signal = explicit pickup/retake language (\"we'll film that later\", \"I forgot to show\", \"let's redo\", \"cut that\").".into(),
        "- clarity: clear | unclear | contradictory. Only for hits; a flub is usually unclear or contradictory.".into(),
        "- quote: a short verbatim excerpt (<=200 chars) from the chunk that proves the hit. Required.".into(),
        "- note: one sentence on what is shown or missing. Say explicitly if a required step is NOT shown.".into(),
        "- Also return signals for pickup/retake/audio/blocked/missing-step moments anywhere in the chunk.".into(),
        String::new(),
        "Return ONLY this JSON (no prose, no markdown):".into(),
        "{\"hits\":[{\"item\":\"tools.felt-types\",\"start\":0,\"end\":0,\"quote\":\"...\",\"confidence\":0.0,\"kind\":\"teach|demo|mention|flub\",\"clarity\":\"clear|unclear|contradictory\",\"note\":\"...\"}],\"signals\":[{\"type\":\"pickup|retake|audio|flub|blocked|missing-step\",\"start\":0,\"end\":0,\"quote\":\"...\"}]}".into(),
        String::new(),
        format!(
            "TRANSCRIPT CHUNK {}/{} [{}-{}]:",
            chunk.index + 1,
            chunk_count,
            one_decimal(chunk.start),
            one_decimal(chunk.end)
        ),
        chunk.text.clone(),
    ]
    .join("\n")
}

#[cfg(test)]
#[path = "map_tests.rs"]
mod tests;
