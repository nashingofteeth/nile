//! Transcripts: content-addressed words in asset source seconds.

use serde::{Deserialize, Serialize};

use crate::time::{Seconds, rational_ser};

use super::AnalysisError;
use super::fnv1a64;

/// Version of the on-disk transcript shape. A build that does not know this
/// version rejects the file; there is no migration code.
pub const TRANSCRIPT_VERSION: u32 = 1;

/// One recognised word, in **asset source seconds** — the same time base as
/// `Clip::asset_in`/`asset_out`, so mapping to the timeline goes through the
/// clip's speed and a trim cuts the word exactly where the model says it does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Word {
    /// The recognised text.
    pub text: String,
    /// Start in asset source seconds.
    #[serde(with = "rational_ser")]
    pub start: Seconds,
    /// End in asset source seconds (exclusive).
    #[serde(with = "rational_ser")]
    pub end: Seconds,
}

/// A whole transcript for one asset, in canonical word order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    /// Schema version ([`TRANSCRIPT_VERSION`]).
    pub version: u32,
    /// The asset the source times belong to.
    pub asset: u32,
    /// The recognised words.
    pub words: Vec<Word>,
}

impl Transcript {
    /// Build a v1 transcript, sorting the words into canonical order.
    ///
    /// Sorting here (not only in [`Transcript::canonical_bytes`]) means two
    /// imports of the same words in a different order agree on one hash;
    /// duplicates are kept because a transcript may legitimately repeat a word
    /// at the same time (two speakers, a stutter).
    pub fn new(asset: u32, mut words: Vec<Word>) -> Self {
        words.sort_by(|a, b| (&a.start, &a.end, &a.text).cmp(&(&b.start, &b.end, &b.text)));
        Self {
            version: TRANSCRIPT_VERSION,
            asset,
            words,
        }
    }

    /// The words in canonical order. Cheap enough to do on every call: a
    /// transcript is a human-scale list, and a canonical order that only
    /// holds for values built by [`Transcript::new`] would let a parsed
    /// transcript hash differently from the same words imported locally.
    pub(super) fn sorted(&self) -> Vec<Word> {
        let mut words = self.words.clone();
        words.sort_by(|a, b| (&a.start, &a.end, &a.text).cmp(&(&b.start, &b.end, &b.text)));
        words
    }

    /// Refuse words that cannot be true of an asset: a version we do not
    /// know, empty text, a negative or zero-width span, and (when the caller
    /// knows the probe) a word past the asset's end.
    pub fn validate(&self, asset_duration: Option<Seconds>) -> Result<(), AnalysisError> {
        if self.version != TRANSCRIPT_VERSION {
            return Err(AnalysisError::Invalid(format!(
                "unsupported transcript version {} (expected {TRANSCRIPT_VERSION})",
                self.version
            )));
        }
        let zero = Seconds::from_integer(0);
        for (index, word) in self.words.iter().enumerate() {
            if word.text.is_empty() {
                return Err(AnalysisError::Invalid(format!(
                    "word {index} has empty text"
                )));
            }
            if word.start < zero {
                return Err(AnalysisError::Invalid(format!(
                    "word {index} ({:?}) starts before zero",
                    word.text
                )));
            }
            if word.end <= word.start {
                return Err(AnalysisError::Invalid(format!(
                    "word {index} ({:?}) ends before it starts",
                    word.text
                )));
            }
            if let Some(duration) = asset_duration
                && word.end > duration
            {
                return Err(AnalysisError::Invalid(format!(
                    "word {index} ({:?}) ends past the asset ({} s)",
                    word.text,
                    crate::time::format_seconds(&duration)
                )));
            }
        }
        Ok(())
    }

    /// The exact bytes the hash is taken over: canonical JSON, no whitespace,
    /// rational times as `"n/d"` strings.
    pub fn canonical_bytes(&self) -> Vec<u8> {
        let canonical = Self {
            version: self.version,
            asset: self.asset,
            words: self.sorted(),
        };
        // A struct of strings and rationals cannot fail to serialise; the
        // `expect` documents that rather than hiding a broken store behind an
        // empty file.
        serde_json::to_vec(&canonical).expect("a transcript serialises")
    }

    /// Content address of these words: `t1-` plus 16 lowercase hex digits.
    pub fn hash(&self) -> String {
        format!("t1-{:016x}", fnv1a64(&self.canonical_bytes()))
    }
}

/// Words pasted in by a front-end before they are attached to an asset. A
/// separate type so the caller cannot build a `Transcript` with a version it
/// did not choose.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct TranscriptInput {
    /// The words, in the order the front-end supplied them.
    pub words: Vec<Word>,
}

/// One transcript as a listing reports it: its address and the facts a client
/// needs to choose one without loading the words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptSummary {
    /// Content address (`t1-` plus 16 hex digits).
    pub hash: String,
    /// The asset the source times belong to.
    pub asset: u32,
    /// How many words the transcript holds.
    pub words: u64,
}

impl TranscriptSummary {
    /// Summarize `transcript`, whose stored address is `hash`.
    pub fn of(hash: impl Into<String>, transcript: &Transcript) -> Self {
        Self {
            hash: hash.into(),
            asset: transcript.asset,
            words: transcript.words.len() as u64,
        }
    }
}
