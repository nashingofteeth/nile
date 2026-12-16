//! Turn a mined selection into the planner candidate and read it safely.
//!
//! A selection is stale when the media or transcript behind it changed. The
//! identity check is metadata (name, duration, byte length, mtime) plus the
//! transcript's content address; a content hash of a multi-gigabyte source at
//! plan time would cost more than it protects. The window is clamped to the
//! asset and must still contain words, so a copied selection cannot request
//! footage the project no longer has.

use nle_core::analysis::Transcript;
use nle_core::{Project, Seconds, Word};
use nle_expert_kit::ExpertContext;

use crate::candidate::{Candidate, CandidateSource};
use crate::error::Error;
use crate::selection::{SELECTION_SCHEMA, SelectedClip, Selection};

pub(crate) fn read_selection(
    context: &ExpertContext,
    path: Option<&std::path::Path>,
) -> Result<Option<Selection>, Error> {
    let explicit = path.is_some();
    let path = path.unwrap_or_else(|| std::path::Path::new("selections/selection.json"));
    let store = context.artifacts();
    match store.read(path) {
        Ok(bytes) => {
            let full = store.root().join(path);
            // Check the schema before deserializing: an older shape may be
            // missing fields, and the useful error is "unsupported", not a
            // serde missing-field message.
            let value: serde_json::Value =
                serde_json::from_slice(&bytes).map_err(|error| Error::Json {
                    path: full.clone(),
                    detail: error.to_string(),
                })?;
            let schema = value["schema"].as_str().unwrap_or_default();
            if schema != SELECTION_SCHEMA {
                return Err(Error::SelectionSchema {
                    found: schema.to_string(),
                });
            }
            let selection: Selection =
                serde_json::from_value(value).map_err(|error| Error::Json {
                    path: full,
                    detail: error.to_string(),
                })?;
            Ok(Some(selection))
        }
        Err(error) => {
            let full = store.root().join(path);
            match std::fs::metadata(&full) {
                Ok(_) => Err(error.into()),
                Err(meta) if meta.kind() == std::io::ErrorKind::NotFound && explicit => {
                    Err(Error::MissingSelection { path: full })
                }
                Err(meta) if meta.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(meta) => Err(Error::Io {
                    path: full,
                    detail: meta.to_string(),
                }),
            }
        }
    }
}

/// Turn the first single-span selected clip into a planner candidate.
///
/// The planner pastes one source window; a composite needs several edits and
/// is a later slice, so it is skipped rather than silently truncated. The
/// asset metadata (name, duration, size, mtime) and transcript hash are checked
/// so a selection whose media metadata changed is refused instead of mining
/// the wrong media.
pub fn candidate_from_selection(
    selection: &Selection,
    project: &Project,
    project_root: &std::path::Path,
    transcripts: &[Transcript],
) -> Result<Candidate, Error> {
    candidate_from_selection_at(selection, project, project_root, transcripts, 0)
}

/// Like [`candidate_from_selection`] but selects slice `index` from a
/// multi-clip selection.
pub fn candidate_from_selection_at(
    selection: &Selection,
    project: &Project,
    project_root: &std::path::Path,
    transcripts: &[Transcript],
    index: usize,
) -> Result<Candidate, Error> {
    let wanted = std::path::Path::new(&selection.asset_name)
        .file_name()
        .ok_or_else(|| Error::MissingAsset(selection.asset_name.clone()))?;
    let asset = project
        .media
        .iter()
        .find(|asset| asset.id == selection.asset && asset.path.file_name() == Some(wanted))
        .ok_or_else(|| Error::StaleSelection {
            name: selection.asset_name.clone(),
        })?;
    let duration = asset.duration();
    let asset_path = if asset.path.is_absolute() {
        asset.path.clone()
    } else {
        project_root.join(&asset.path)
    };
    let metadata = std::fs::metadata(&asset_path).ok();
    let bytes = metadata.as_ref().map(|meta| meta.len());
    let modified = metadata
        .and_then(|meta| meta.modified().ok())
        .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|elapsed| elapsed.as_millis() as u64);
    let changed = selection
        .asset_duration
        .is_some_and(|recorded| duration != Some(recorded))
        || selection
            .asset_bytes
            .is_some_and(|recorded| bytes != Some(recorded))
        || selection
            .asset_modified_ms
            .is_some_and(|recorded| modified != Some(recorded));
    if changed {
        return Err(Error::StaleSelection {
            name: selection.asset_name.clone(),
        });
    }
    let transcript = transcripts
        .iter()
        .find(|transcript| {
            transcript.asset == asset.id && transcript.hash() == selection.transcript_hash
        })
        .ok_or(Error::MissingTranscript)?;
    let clip: &SelectedClip = selection
        .clips
        .get(index)
        .ok_or(Error::NoSelectionCandidate)?;
    let mut moments: Vec<crate::candidate::CandidateMoment> = Vec::new();
    if clip.moments.len() > 1 {
        for moment in &clip.moments {
            let start = moment.start.max(Seconds::from_integer(0));
            let mut end = moment.end;
            if let Some(duration) = duration {
                end = end.min(duration);
            }
            if end > start {
                moments.push(crate::candidate::CandidateMoment { start, end });
            }
        }
    }
    if moments.len() < 2 {
        moments.clear();
    }
    let (start, end) = if let Some(first) = moments.first() {
        (
            first.start,
            moments.last().map_or(first.end, |last| last.end),
        )
    } else {
        let start = clip.start.max(Seconds::from_integer(0));
        let mut end = clip.end;
        if let Some(duration) = duration {
            end = end.min(duration);
            if start >= duration {
                return Err(Error::StaleSelection {
                    name: selection.asset_name.clone(),
                });
            }
        }
        (start, end)
    };
    if end <= start {
        return Err(Error::NoSelectionCandidate);
    }
    let spans: Vec<(Seconds, Seconds)> = if moments.is_empty() {
        vec![(start, end)]
    } else {
        moments
            .iter()
            .map(|moment| (moment.start, moment.end))
            .collect()
    };
    let words: Vec<Word> = transcript
        .words
        .iter()
        .filter(|word| {
            spans
                .iter()
                .any(|(span_start, span_end)| word.end > *span_start && word.start < *span_end)
        })
        .cloned()
        .collect();
    if words.is_empty() {
        return Err(Error::NoSelectionWords);
    }
    let rationale = if clip.reason.trim().is_empty() {
        format!("selected: {}", clip.quote)
    } else {
        clip.reason.clone()
    };
    let rationale = match &selection.review_error {
        Some(error) => format!("{rationale} [review failed: {error}]"),
        None => rationale,
    };
    let rank = selection
        .clips
        .iter()
        .position(|candidate| candidate.id == clip.id)
        .unwrap_or(0);
    Ok(Candidate {
        source: CandidateSource::Selection,
        asset: asset.id,
        asset_name: asset
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| asset.path.to_string_lossy().into_owned()),
        start,
        end,
        moments,
        words,
        score: (selection.clips.len() - rank) as u64,
        rationale,
    })
}
