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
    let hash = context.add_transcript(asset.id, fixture.words.clone())?;
    Ok(SeedResult {
        hash,
        asset: asset.id,
    })
}
