//! Read-only inspection of the project the clip expert is about to edit.

use nle_core::TrackKind;
use nle_expert_kit::ExpertContext;
use serde::Serialize;

use crate::error::Error;
use crate::preflight::preflight;

/// What the clip expert sees before planning a clip.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Inspection {
    /// Project revision at inspection time.
    pub revision: u64,
    /// Active sequence id, when the project has one.
    pub active_sequence: Option<u32>,
    /// Number of sequences in the project.
    pub sequences: usize,
    /// Number of video tracks on the active sequence.
    pub video_tracks: usize,
    /// Number of pooled media assets.
    pub media: usize,
    /// Number of stored transcripts.
    pub transcripts: usize,
    /// Whether a stored selection exists in the expert workspace.
    pub selection: bool,
}

/// Read the project, preflight it and summarize what planning will use.
///
/// No project or analysis state is written and no model or media process is
/// started; opening the kit context may prepare its empty workspace/cases
/// directories. Inspect never creates runs, selections, certifications or
/// edits.
pub fn inspect(context: &mut ExpertContext) -> Result<Inspection, Error> {
    let project = context.show()?;
    preflight(&project)?;
    let transcripts = context.transcripts()?;
    let active_sequence = (!project.sequences.is_empty()).then(|| project.active_id());
    let video_tracks = active_sequence
        .and_then(|id| project.sequence(id))
        .map_or(0, |sequence| {
            sequence
                .timeline
                .tracks
                .iter()
                .filter(|track| track.kind == TrackKind::Video)
                .count()
        });
    Ok(Inspection {
        revision: project.revision,
        active_sequence,
        sequences: project.sequences.len(),
        video_tracks,
        media: project.media.len(),
        transcripts: transcripts.len(),
        selection: context
            .artifacts()
            .read("selections/selection.json")
            .is_ok(),
    })
}
