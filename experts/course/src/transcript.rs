//! Mic transcript helpers: resolve a group part, add words and pick a record.
//!
//! Words are stored by nile (`analysis.add`), not by the expert. The project
//! revision and history stay untouched; a read-only expert only gains the
//! analysis sidecar it explicitly asked for.

use std::path::Path;

use nle_core::analysis::TranscriptSummary;
use nle_core::{Project, Seconds, Transcript, TranscriptInput, Word};

use crate::error::CourseError;
use crate::model::{GroupKey, Role};
use crate::nile::CourseNile;

/// Resolve a mic group's 1-based part to its pooled asset id.
///
/// The name is matched by its parsed key, so `S1/MIC 01` and `MIC 1` find the
/// same group as `S1/MIC 1`.
pub fn resolve_mic_asset(
    project: &Project,
    group_name: &str,
    part: usize,
) -> Result<u32, CourseError> {
    let wanted = GroupKey::parse(group_name).ok_or_else(|| {
        CourseError::Invalid(format!("{group_name:?} is not a <shoot>/MIC n group"))
    })?;
    match wanted.role {
        Role::Mic { .. } => {}
        Role::Camera { .. } => {
            return Err(CourseError::Invalid(format!(
                "{group_name:?} is not a <shoot>/MIC n group"
            )));
        }
    }
    let group = project
        .groups
        .iter()
        .find(|group| GroupKey::parse(&group.name).as_ref() == Some(&wanted))
        .ok_or_else(|| CourseError::Invalid(format!("no media group named {group_name:?}")))?;
    if part == 0 {
        return Err(CourseError::Invalid("part numbers are 1-based".into()));
    }
    group
        .parts
        .get(part - 1)
        .map(|part| part.asset)
        .ok_or_else(|| {
            CourseError::Invalid(format!(
                "{group_name:?} has {} part(s), not part {part}",
                group.parts.len()
            ))
        })
}

/// Validate `words` locally, then store them for `asset` through nile.
pub fn add_transcript(
    nile: &mut dyn CourseNile,
    project: &Project,
    group_name: &str,
    part: usize,
    words: Vec<Word>,
) -> Result<String, CourseError> {
    let asset = resolve_mic_asset(project, group_name, part)?;
    let duration = project.asset(asset).and_then(|asset| asset.duration());
    let transcript = Transcript::new(asset, words);
    transcript
        .validate(duration)
        .map_err(|error| CourseError::Invalid(error.to_string()))?;
    nile.add_transcript(asset, transcript.words)
}

/// Read a `--words` JSON document.
pub fn read_words(path: &Path) -> Result<Vec<Word>, CourseError> {
    let bytes = std::fs::read(path).map_err(|e| CourseError::io(path, e))?;
    let input: TranscriptInput =
        serde_json::from_slice(&bytes).map_err(|e| CourseError::json(path, e))?;
    Ok(input.words)
}

/// Pick one transcript per asset: most words first, then the smallest hash.
pub fn best_transcript(summaries: &[TranscriptSummary], asset: u32) -> Option<&TranscriptSummary> {
    summaries
        .iter()
        .filter(|summary| summary.asset == asset)
        .min_by(|left, right| {
            left.words
                .cmp(&right.words)
                .reverse()
                .then_with(|| left.hash.cmp(&right.hash))
        })
}

/// How many words a transcript covers; useful in tests and reports.
pub fn word_span(words: &[Word]) -> Seconds {
    words.iter().fold(Seconds::from_integer(0), |total, word| {
        total + word.end - word.start
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_most_complete_transcript_wins_and_ties_break_on_hash() {
        let summaries = vec![
            TranscriptSummary {
                hash: "t1-b".into(),
                asset: 1,
                words: 2,
            },
            TranscriptSummary {
                hash: "t1-a".into(),
                asset: 1,
                words: 2,
            },
            TranscriptSummary {
                hash: "t1-c".into(),
                asset: 2,
                words: 9,
            },
        ];
        assert_eq!(best_transcript(&summaries, 1).unwrap().hash, "t1-a");
        assert_eq!(best_transcript(&summaries, 2).unwrap().hash, "t1-c");
        assert!(best_transcript(&summaries, 3).is_none());
    }
}
