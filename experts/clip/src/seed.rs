//! Store a checked-in transcript fixture through `analysis.add`.
//!
//! The slice has no speech-to-text. A fixture names the pooled file and gives
//! exact source times; the expert stores it as nile analysis state, and the
//! selection step discovers it through `analysis.list`.

use std::path::Path;

use nle_core::Word;
use nle_expert_kit::ExpertContext;
use serde::{Deserialize, Serialize};

use crate::error::Error;
use crate::miner::{ModelTime, lenient_time};

/// A transcript fixture: one asset file name plus timed words.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TranscriptFixture {
    /// The pooled asset's file name (`cam_a.mp4`).
    pub asset: String,
    /// Words in source seconds.
    pub words: Vec<Word>,
}

/// What `analysis.add` stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeedResult {
    /// The `t1-…` content address.
    pub hash: String,
    /// The pooled asset id the transcript belongs to.
    pub asset: u32,
}

impl TranscriptFixture {
    /// Read and parse a fixture JSON file.
    pub fn load(path: &Path) -> Result<Self, Error> {
        let text = std::fs::read_to_string(path).map_err(|error| Error::Io {
            path: path.to_path_buf(),
            detail: error.to_string(),
        })?;
        serde_json::from_str(&text).map_err(|error| Error::Json {
            path: path.to_path_buf(),
            detail: error.to_string(),
        })
    }

    /// Read a clipgen `transcript.jsonl` for one pooled asset.
    ///
    /// Each line carries a segment's `start`/`end`/`text` and usually a
    /// `words` list with `w`/`start`/`end`. The word list is preferred: it is
    /// the timing selection needs. A line without word timings still seeds as
    /// one word spanning the segment, so a transcript that only has segments
    /// is usable rather than silently dropped.
    pub fn from_jsonl(asset: impl Into<String>, path: &Path) -> Result<Self, Error> {
        #[derive(Deserialize)]
        struct JsonlLine {
            #[serde(default, deserialize_with = "lenient_time")]
            start: Option<ModelTime>,
            #[serde(default, deserialize_with = "lenient_time")]
            end: Option<ModelTime>,
            #[serde(default)]
            text: String,
            #[serde(default)]
            words: Vec<JsonlWord>,
        }

        #[derive(Deserialize)]
        struct JsonlWord {
            #[serde(default, alias = "text")]
            w: String,
            #[serde(default, deserialize_with = "lenient_time")]
            start: Option<ModelTime>,
            #[serde(default, deserialize_with = "lenient_time")]
            end: Option<ModelTime>,
        }

        let text = std::fs::read_to_string(path).map_err(|error| Error::Io {
            path: path.to_path_buf(),
            detail: error.to_string(),
        })?;
        let mut words = Vec::new();
        let mut skipped = 0_usize;
        for (index, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let parsed: JsonlLine = serde_json::from_str(line).map_err(|error| Error::Json {
                path: path.to_path_buf(),
                detail: format!("line {}: {error}", index + 1),
            })?;
            let mut added = 0;
            let mut unusable = 0;
            for word in parsed.words {
                match (word.start, word.end) {
                    (Some(start), Some(end)) if !word.w.trim().is_empty() => {
                        words.push(Word {
                            text: word.w.trim().to_string(),
                            start: start.0,
                            end: end.0,
                        });
                        added += 1;
                    }
                    _ => unusable += 1,
                }
            }
            // A line whose words lack times still has the segment's own span;
            // seed it as one word rather than dropping the text entirely, and
            // do not count the replaced words as skipped.
            if added == 0 {
                if let (Some(start), Some(end)) = (parsed.start, parsed.end)
                    && !parsed.text.trim().is_empty()
                {
                    words.push(Word {
                        text: parsed.text.trim().to_string(),
                        start: start.0,
                        end: end.0,
                    });
                } else {
                    skipped += unusable.max(1);
                }
            } else {
                skipped += unusable;
            }
        }
        if skipped > 0 {
            eprintln!("warning: skipped {skipped} transcript line(s)/word(s) without usable times");
        }
        Ok(Self {
            asset: asset.into(),
            words,
        })
    }
}

/// Resolve the fixture's asset by file name and store its words.
pub fn seed_transcript(
    context: &mut ExpertContext,
    fixture: &TranscriptFixture,
) -> Result<SeedResult, Error> {
    let project = context.show()?;
    let wanted = Path::new(&fixture.asset)
        .file_name()
        .ok_or_else(|| Error::MissingAsset(fixture.asset.clone()))?;
    let asset = project
        .media
        .iter()
        .find(|asset| asset.path.file_name() == Some(wanted))
        .ok_or_else(|| Error::MissingAsset(fixture.asset.clone()))?;
    let id = asset.id;
    let duration = asset.probe.duration();
    // Real ASR output contains a few inverted or out-of-range words; nile
    // rightly refuses them. Drop them here with a count so one bad token does
    // not sink an otherwise usable transcript.
    let before = fixture.words.len();
    let words: Vec<Word> = fixture
        .words
        .iter()
        .filter(|word| {
            word.end > word.start
                && word.start >= nle_core::Seconds::from_integer(0)
                && duration.is_none_or(|end| word.end <= end)
        })
        .cloned()
        .collect();
    let dropped = before - words.len();
    if dropped > 0 {
        eprintln!(
            "warning: dropped {dropped} transcript word(s) outside their asset or with end <= start"
        );
    }
    let hash = context.add_transcript(id, words)?;
    Ok(SeedResult { hash, asset: id })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::Seconds;

    #[test]
    fn jsonl_prefers_word_times_and_falls_back_to_segment_times() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let path = dir.path().join("transcript.jsonl");
        std::fs::write(
            &path,
            concat!(
                r#"{"start":0.9,"end":4.0,"text":"one two","words":[{"w":" one","start":0.9,"end":1.5},{"w":" two","start":1.5,"end":2.0}]}"#,
                "\n",
                r#"{"start":10.0,"end":12.0,"text":"segment only"}"#,
                "\n",
                r#"{"start":20.0,"text":"no end"}"#,
                "\n",
                r#"{"start":30.0,"end":32.0,"text":"untimed words","words":[{"w":"untimed"}]}"#,
                "\n",
            ),
        )
        .expect("write jsonl");
        let fixture = TranscriptFixture::from_jsonl("cam_a.mp4", &path).expect("parse jsonl");
        assert_eq!(fixture.asset, "cam_a.mp4");
        assert_eq!(fixture.words.len(), 4);
        assert_eq!(fixture.words[0].text, "one");
        assert_eq!(fixture.words[0].start, Seconds::new(9, 10));
        assert_eq!(fixture.words[1].text, "two");
        assert_eq!(fixture.words[2].text, "segment only");
        assert_eq!(fixture.words[2].start, Seconds::from_integer(10));
        assert_eq!(fixture.words[3].text, "untimed words");
        assert_eq!(fixture.words[3].start, Seconds::from_integer(30));
    }
}
