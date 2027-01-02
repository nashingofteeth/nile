//! Sequence summaries on the wire.

use nle_core::{
    AudioSettings, AudioSource, ExportPreset, Fit, Project, Seconds, Sequence, VideoSettings,
};
use serde::{Deserialize, Serialize};

/// Where a sequence came from, as a summary reports it. The model's
/// [`nle_core::SequenceOrigin`] also carries the derive `spec`; a summary
/// names only the source, because the spec is model state a client reads from
/// `project.show`, not something it needs to display "from #N".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SequenceOriginSummary {
    /// Created directly, not derived from another sequence.
    #[default]
    Root,
    /// A snapshot copied from another sequence.
    Derived {
        /// Id of the sequence this one was derived from.
        from: u32,
    },
    /// An origin kind this build does not know (a newer peer added one).
    /// Decoding it as unknown keeps the rest of the summary readable instead
    /// of failing the whole reply.
    #[serde(other)]
    Unknown,
}

impl SequenceOriginSummary {
    /// The summary form of a model [`nle_core::SequenceOrigin`]; the spec is
    /// deliberately dropped.
    pub fn of(origin: &nle_core::SequenceOrigin) -> Self {
        match origin {
            nle_core::SequenceOrigin::Root => Self::Root,
            nle_core::SequenceOrigin::Derived { from, .. } => Self::Derived { from: *from },
        }
    }
}

/// One sequence as the protocol reports it. `active` lives on the enclosing
/// list/reply: exactly one sequence is the session's edit scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SequenceSummary {
    /// The sequence id, from `sequence.list` — not an array index.
    pub id: u32,
    /// The display name.
    pub name: String,
    /// Root or a snapshot of another sequence; missing reads as root.
    #[serde(default)]
    pub origin: SequenceOriginSummary,
    /// Manual edits since the last (re)generation. Regeneration of a derived
    /// sequence refuses a non-zero count unless forced; missing reads as 0.
    #[serde(default)]
    pub manual_edits: u64,
    /// The sequence's frame rate; absent means this sequence has none yet
    /// (it stays `None` until the first clip sets it). There is no
    /// project-level default: the 30 fps a client may display is a
    /// presentation fallback, not a stored rate.
    #[serde(
        default,
        with = "nle_core::time::rational_ser::opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub fps: Option<Seconds>,
    /// Picture settings; absent means this sequence has no output canvas yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<VideoSettings>,
    /// Loudness/fade treatment of the mixed programme.
    #[serde(default)]
    pub audio: AudioSettings,
    /// The sequence's default export tier; missing reads as balanced.
    #[serde(default)]
    pub preset: ExportPreset,
    /// How clips are fitted to the canvas; missing reads as stretch.
    #[serde(default)]
    pub fit: Fit,
    /// Where the sequence's sound comes from; missing reads as mixed.
    #[serde(default)]
    pub audio_source: AudioSource,
    /// The sequence's playhead, in exact rational seconds.
    #[serde(with = "nle_core::time::rational_ser")]
    pub playhead: Seconds,
    /// Clips across every track, not gaps or transitions.
    pub clips: usize,
    /// Direct nested-sequence segments across every track; child contents are
    /// not counted recursively. Omitted for older peers when zero.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub nested: usize,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

impl SequenceSummary {
    /// Summarize `sequence` for the wire.
    pub fn of(sequence: &Sequence) -> Self {
        let clips = sequence
            .timeline
            .tracks
            .iter()
            .flat_map(|track| track.segments.iter())
            .filter(|segment| matches!(segment, nle_core::timeline::Segment::Clip(_)))
            .count();
        let nested = sequence
            .timeline
            .tracks
            .iter()
            .flat_map(|track| track.segments.iter())
            .filter(|segment| matches!(segment, nle_core::timeline::Segment::Sequence(_)))
            .count();
        Self {
            id: sequence.id,
            name: sequence.name.clone(),
            origin: SequenceOriginSummary::of(&sequence.origin),
            manual_edits: sequence.manual_edits,
            fps: sequence.fps,
            video: sequence.video.clone(),
            audio: sequence.audio,
            preset: sequence.export_preset,
            fit: sequence.fit,
            audio_source: sequence.audio_source,
            playhead: sequence.playhead,
            clips,
            nested,
        }
    }
}

/// `sequence.list` result: every sequence plus the active id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SequenceList {
    /// The project revision when the list was taken.
    pub revision: u64,
    /// The active sequence id.
    pub active: u32,
    /// Every sequence, in project order.
    pub sequences: Vec<SequenceSummary>,
}

impl SequenceList {
    /// Snapshot every sequence and the active id from `project`.
    pub fn of(project: &Project) -> Self {
        Self {
            revision: project.revision,
            active: project.active_id(),
            sequences: project.sequences.iter().map(SequenceSummary::of).collect(),
        }
    }
}
