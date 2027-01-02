//! Pure evidence report for `intent.preview`.
//!
//! A proposal's preview carries its own justification: a clip-level diff of
//! what would change, verdicts from the existing expectation checks against
//! the hypothetical timeline, bounded references to review stills, audio and
//! projected render reports, and the intent's server-built provenance. No
//! process or file is touched here; rendering stays outside `nle-core`.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::analysis::AnalysisSource;
use crate::annotation::{Annotation, AnnotationKind};
use crate::expect::{CheckOutcome, evaluate_with};
use crate::project::{AudioSource, Project, Sequence};
use crate::provenance::Actor;
use crate::report::{RenderReport, frame_edge};
use crate::time::{
    Seconds, checked_add, checked_div, checked_sub, frames_to_seconds, rational_ser,
};
use crate::timeline::{Segment, Track, TrackKind};

use super::Intent;

/// Maximum timestamped still references in one preview bundle.
pub const MAX_EVIDENCE_STILLS: usize = 8;
/// Maximum audio summaries in one preview bundle.
pub const MAX_EVIDENCE_AUDIO_SUMMARIES: usize = 2;
/// Maximum projected report references in one preview bundle.
pub const MAX_EVIDENCE_REPORTS: usize = 2;
/// Columns suggested for a review contact sheet.
pub const CONTACT_SHEET_COLUMNS: u32 = 3;

/// Who proposed the intent behind a preview bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceProvenance {
    /// Stored intent id.
    pub intent: u64,
    /// Expert name.
    pub expert: String,
    /// Expert version.
    pub expert_version: String,
    /// Server-built provenance actor (`Agent("<expert>/<version>")`).
    pub actor: Actor,
    /// Project revision the proposal was built against.
    pub base_revision: u64,
    /// Creation time (unix milliseconds).
    pub created: u64,
}

/// The structured, review-facing difference between the base project and
/// the hypothetical post-intent project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvidenceDiff {
    /// Every added, removed or changed sequence, ordered by sequence id.
    pub sequences: Vec<SequenceEvidence>,
    /// The playhead before and after the hypothetical edit, what it anchored
    /// to, and any explicit action-requested position.
    pub playhead: PlayheadEvidence,
}

/// One sequence's evidence diff.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SequenceEvidence {
    /// Sequence id.
    pub sequence: u32,
    /// Sequence settings changed (name, fps, canvas, audio, fit, source, preset).
    pub settings_changed: bool,
    /// Timeline duration before; `None` for an added sequence.
    #[serde(
        default,
        with = "rational_ser::opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub before_duration: Option<Seconds>,
    /// Timeline duration after; `None` for a removed sequence.
    #[serde(
        default,
        with = "rational_ser::opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub after_duration: Option<Seconds>,
    /// Exact signed duration change (`after - before`, treating absent as
    /// zero).
    #[serde(with = "rational_ser::signed")]
    pub duration_delta: Seconds,
    /// Changed or added/removed tracks in 0-based index order.
    pub tracks: Vec<TrackEvidence>,
}

/// One track's evidence diff.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackEvidence {
    /// 0-based track index.
    pub track: usize,
    /// Segment count before; `None` for an added track.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_segments: Option<usize>,
    /// Segment count after; `None` for a removed track.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_segments: Option<usize>,
    /// The segment list changed (clips, gaps, text, adjustments, transitions).
    pub segments_changed: bool,
    /// The track kind changed.
    pub kind_changed: bool,
    /// The mute flag changed.
    pub muted_changed: bool,
    /// The track's sync opt-out changed.
    pub sync_changed: bool,
    /// Clip ids added on this track.
    pub added_clips: Vec<u32>,
    /// Clip ids removed from this track.
    pub removed_clips: Vec<u32>,
    /// Clip ids still on this track whose clip data changed.
    pub changed_clips: Vec<u32>,
}

/// What the pre-edit playhead anchored to before an edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "on", rename_all = "snake_case")]
pub enum PlayheadAnchor {
    /// A clip's media frame, which the edit tries to keep.
    Clip {
        /// Clip id.
        clip: u32,
        /// Source time in that clip.
        #[serde(with = "rational_ser")]
        source: Seconds,
    },
    /// A gap.
    Gap,
    /// A text title.
    Text {
        /// Text segment id.
        id: u32,
    },
    /// An adjustment layer.
    Adjustment {
        /// Adjustment segment id.
        id: u32,
    },
    /// A transition blend.
    Transition {
        /// Transition segment id.
        id: u32,
    },
}

/// Playhead and anchor consequences of the hypothetical edit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayheadEvidence {
    /// Active sequence before applying.
    pub sequence_before: u32,
    /// Active sequence after applying.
    pub sequence_after: u32,
    /// Stored playhead before applying, in exact timeline seconds.
    #[serde(with = "rational_ser")]
    pub before: Seconds,
    /// What the pre-edit playhead anchored to, when it was over a segment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<PlayheadAnchor>,
    /// Explicit action-requested playhead, when the action named one.
    #[serde(
        default,
        with = "rational_ser::opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub explicit: Option<Seconds>,
    /// Predicted stored playhead after applying, clamped to the new timeline.
    #[serde(with = "rational_ser")]
    pub after: Seconds,
    /// Whether the active sequence or playhead position would change.
    pub moved: bool,
}

/// One evaluated expectation from the preview.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExpectationVerdict {
    /// Target sequence the expectation would attach to.
    pub sequence: u32,
    /// Existing check result and report fields (`pass`, `fail` or
    /// `unverifiable`).
    #[serde(flatten)]
    pub outcome: CheckOutcome,
}

/// Bounded references for the human review surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct EvidenceRefs {
    /// Timestamped still positions, bounded by [`MAX_EVIDENCE_STILLS`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stills: Vec<StillRef>,
    /// Optional contact-sheet window for the first referenced sequence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_sheet: Option<ContactSheetRef>,
    /// Per-changed-sequence audio summaries, bounded by
    /// [`MAX_EVIDENCE_AUDIO_SUMMARIES`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio_summary: Vec<AudioSummaryRef>,
    /// Projected render-report references for changed or checked sequences,
    /// bounded by [`MAX_EVIDENCE_REPORTS`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reports: Vec<ReportEvidenceRef>,
}

/// A timestamped still reference in the hypothetical timeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StillRef {
    /// Sequence the still belongs to.
    pub sequence: u32,
    /// Exact quantized frame time on that sequence.
    #[serde(with = "rational_ser")]
    pub at: Seconds,
    /// 0-based output frame index at [`StillRef::at`].
    pub frame: i64,
    /// Changed clip id associated with the still, when any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<u32>,
}

/// A bounded contact-sheet request window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactSheetRef {
    /// Sequence the sheet would sample.
    pub sequence: u32,
    /// Window start, in exact timeline seconds.
    #[serde(with = "rational_ser")]
    pub start: Seconds,
    /// Window end, in exact timeline seconds.
    #[serde(with = "rational_ser")]
    pub end: Seconds,
    /// Suggested columns.
    pub columns: u32,
    /// Whether to stamp column timestamps.
    pub timestamps: bool,
}

/// Audio summary before/after for one changed sequence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioSummaryRef {
    /// Sequence summarized.
    pub sequence: u32,
    /// Audio settings before; `None` for an added sequence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<AudioSnapshot>,
    /// Audio settings after; `None` for a removed sequence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<AudioSnapshot>,
}

/// Pure summary of a sequence's audio post and track material.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioSnapshot {
    /// Timeline length in exact seconds.
    #[serde(with = "rational_ser")]
    pub duration: Seconds,
    /// Whether any audible material exists.
    pub has_audio: bool,
    /// Sequence audio source rule.
    pub audio_source: AudioSource,
    /// Normalize post enabled.
    pub normalize: bool,
    /// Programme fade-in duration.
    #[serde(with = "rational_ser")]
    pub fade_in: Seconds,
    /// Programme fade-out duration.
    #[serde(with = "rational_ser")]
    pub fade_out: Seconds,
    /// Number of audio tracks.
    pub audio_tracks: usize,
    /// Number of clip segments on audio tracks.
    pub audio_clips: usize,
}

/// A projected render-report reference for preview expectation checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportEvidenceRef {
    /// Sequence the report would describe.
    pub sequence: u32,
    /// Revision used by the check.
    pub revision: u64,
    /// Planned output frame count.
    pub frame_count: i64,
    /// Number of expectation verdicts evaluated against it.
    pub expectations: usize,
}

/// The complete pure evidence bundle returned by `intent.preview`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvidenceBundle {
    /// Server-built proposal provenance.
    pub provenance: EvidenceProvenance,
    /// Structured clip/track/playhead diff.
    pub diff: EvidenceDiff,
    /// Existing-check verdicts for the intent's expectations.
    pub expectations: Vec<ExpectationVerdict>,
    /// Bounded review references.
    pub refs: EvidenceRefs,
}

impl EvidenceBundle {
    /// Build a bundle from the pre/post project snapshots and the
    /// expectation annotations the hypothetical apply added. Returns the
    /// typed flatten refusal when a projected report cannot expand nested
    /// windows, instead of panicking the preview/server worker.
    pub fn build(
        before: &Project,
        after: &Project,
        new_expectations: &[Annotation],
        intent: &Intent,
        playhead: PlayheadEvidence,
        analysis: &dyn AnalysisSource,
    ) -> Result<Self, crate::IntentError> {
        let diff = EvidenceDiff::new(before, after, playhead);
        let expectations = expectation_verdicts(after, new_expectations, analysis)?;
        let refs = EvidenceRefs::build(before, after, &diff, &expectations);
        Ok(Self {
            provenance: EvidenceProvenance {
                intent: intent.id,
                expert: intent.expert.clone(),
                expert_version: intent.expert_version.clone(),
                actor: intent.actor.clone(),
                base_revision: intent.base_revision,
                created: intent.created,
            },
            diff,
            expectations,
            refs,
        })
    }
}

impl EvidenceDiff {
    fn new(before: &Project, after: &Project, playhead: PlayheadEvidence) -> Self {
        let mut ids: Vec<u32> = before
            .sequences
            .iter()
            .map(|sequence| sequence.id)
            .chain(after.sequences.iter().map(|sequence| sequence.id))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        let mut sequences = Vec::new();
        for id in ids {
            let old = before.sequence(id);
            let new = after.sequence(id);
            if old == new {
                continue;
            }
            let tracks = track_evidence(old, new);
            let before_duration = old.map(|sequence| sequence.timeline.end());
            let after_duration = new.map(|sequence| sequence.timeline.end());
            let zero = Seconds::from_integer(0);
            let duration_delta = checked_sub(
                &after_duration.unwrap_or(zero),
                &before_duration.unwrap_or(zero),
            )
            .unwrap_or(zero);
            let settings_changed = old.is_some_and(|old| {
                new.is_some_and(|new| {
                    old.name != new.name
                        || old.fps != new.fps
                        || old.video != new.video
                        || old.audio != new.audio
                        || old.fit != new.fit
                        || old.audio_source != new.audio_source
                        || old.export_preset != new.export_preset
                })
            });
            if settings_changed
                || !tracks.is_empty()
                || before_duration != after_duration
                || old.is_none()
                || new.is_none()
            {
                sequences.push(SequenceEvidence {
                    sequence: id,
                    settings_changed,
                    before_duration,
                    after_duration,
                    duration_delta,
                    tracks,
                });
            }
        }
        Self {
            sequences,
            playhead,
        }
    }
}

fn track_evidence(before: Option<&Sequence>, after: Option<&Sequence>) -> Vec<TrackEvidence> {
    let old_tracks = before.map(|sequence| sequence.timeline.tracks.as_slice());
    let new_tracks = after.map(|sequence| sequence.timeline.tracks.as_slice());
    let max = old_tracks
        .map_or(0, <[Track]>::len)
        .max(new_tracks.map_or(0, <[Track]>::len));
    let mut changes = Vec::new();
    for ti in 0..max {
        let old = old_tracks.and_then(|tracks| tracks.get(ti));
        let new = new_tracks.and_then(|tracks| tracks.get(ti));
        if old.is_some() && old == new {
            continue;
        }
        let before_clips = old.map(clip_map).unwrap_or_default();
        let after_clips = new.map(clip_map).unwrap_or_default();
        let added_clips = after_clips
            .keys()
            .filter(|id| !before_clips.contains_key(id))
            .copied()
            .collect();
        let removed_clips = before_clips
            .keys()
            .filter(|id| !after_clips.contains_key(id))
            .copied()
            .collect();
        let changed_clips = before_clips
            .keys()
            .filter(|id| {
                after_clips
                    .get(id)
                    .is_some_and(|after_clip| before_clips[id] != *after_clip)
            })
            .copied()
            .collect();
        let segments_changed = old
            .zip(new)
            .is_some_and(|(old, new)| old.segments != new.segments);
        changes.push(TrackEvidence {
            track: ti,
            before_segments: old.map(|track| track.segments.len()),
            after_segments: new.map(|track| track.segments.len()),
            segments_changed,
            kind_changed: old.zip(new).is_some_and(|(old, new)| old.kind != new.kind),
            muted_changed: old
                .zip(new)
                .is_some_and(|(old, new)| old.muted != new.muted),
            sync_changed: old.zip(new).is_some_and(|(old, new)| old.sync != new.sync),
            added_clips,
            removed_clips,
            changed_clips,
        });
    }
    changes
}

fn clip_map(track: &Track) -> BTreeMap<u32, &crate::timeline::Clip> {
    track
        .segments
        .iter()
        .filter_map(|segment| match segment {
            Segment::Clip(clip) => Some((clip.id, clip)),
            _ => None,
        })
        .collect()
}

fn expectation_verdicts(
    after: &Project,
    new_expectations: &[Annotation],
    analysis: &dyn AnalysisSource,
) -> Result<Vec<ExpectationVerdict>, crate::IntentError> {
    let mut reports: BTreeMap<u32, (Project, RenderReport)> = BTreeMap::new();
    let mut verdicts = Vec::with_capacity(new_expectations.len());
    for annotation in new_expectations {
        if !matches!(annotation.kind, AnnotationKind::Expectation { .. }) {
            continue;
        }
        let sequence = annotation.sequence;
        if let std::collections::btree_map::Entry::Vacant(entry) = reports.entry(sequence) {
            let Some(scoped) = sequence_clone(after, sequence) else {
                continue;
            };
            let frame_count = planned_frames(&scoped);
            let report =
                RenderReport::try_build(&scoped, Path::new("<preview>"), frame_count, None)?;
            entry.insert((scoped, report));
        }
        let (project, report) = &reports[&sequence];
        let outcome = evaluate_with(project, report, annotation, analysis);
        verdicts.push(ExpectationVerdict { sequence, outcome });
    }
    Ok(verdicts)
}

fn sequence_clone(project: &Project, sequence: u32) -> Option<Project> {
    let mut scoped = project.clone();
    scoped.select_sequence(sequence).ok()?;
    Some(scoped)
}

fn effective_fps(sequence: &Sequence) -> Seconds {
    sequence
        .fps
        .filter(|fps| *fps > Seconds::from_integer(0))
        .unwrap_or_else(|| Seconds::from_integer(30))
}

fn planned_frames(project: &Project) -> i64 {
    frame_edge(
        &project.timeline.end(),
        &effective_fps(project.active_sequence()),
    )
    .max(0)
}

impl EvidenceRefs {
    fn build(
        before: &Project,
        after: &Project,
        diff: &EvidenceDiff,
        verdicts: &[ExpectationVerdict],
    ) -> Self {
        let stills = build_stills(after, diff);
        let contact_sheet = build_contact_sheet(after, diff, &stills);
        let audio_summary = build_audio_summaries(before, after, diff);
        let reports = build_reports(after, diff, verdicts);
        Self {
            stills,
            contact_sheet,
            audio_summary,
            reports,
        }
    }
}

fn build_stills(after: &Project, diff: &EvidenceDiff) -> Vec<StillRef> {
    let mut stills: BTreeMap<(u32, i64), StillRef> = BTreeMap::new();
    for sequence_diff in &diff.sequences {
        let Some(sequence) = after.sequence(sequence_diff.sequence) else {
            continue;
        };
        for track_diff in &sequence_diff.tracks {
            for id in track_diff
                .added_clips
                .iter()
                .chain(&track_diff.changed_clips)
            {
                if stills.len() >= MAX_EVIDENCE_STILLS {
                    return stills.into_values().collect();
                }
                if let Some(at) = clip_midpoint(sequence, *id) {
                    push_still(&mut stills, sequence, Some(*id), at);
                }
            }
        }
    }
    if stills.is_empty() {
        let candidates = diff
            .sequences
            .iter()
            .filter_map(|sequence_diff| after.sequence(sequence_diff.sequence))
            .chain(std::iter::once(after.active_sequence()));
        for sequence in candidates {
            let at = if sequence.id == diff.playhead.sequence_after {
                diff.playhead.after
            } else {
                sequence.playhead
            };
            push_still(&mut stills, sequence, None, at);
            if !stills.is_empty() {
                break;
            }
        }
    }
    stills.into_values().collect()
}

fn push_still(
    stills: &mut BTreeMap<(u32, i64), StillRef>,
    sequence: &Sequence,
    clip: Option<u32>,
    at: Seconds,
) {
    if stills.len() >= MAX_EVIDENCE_STILLS {
        return;
    }
    let Some((frame, at)) = quantize_still(sequence, at) else {
        return;
    };
    stills.entry((sequence.id, frame)).or_insert(StillRef {
        sequence: sequence.id,
        at,
        frame,
        clip,
    });
}

fn clip_midpoint(sequence: &Sequence, clip_id: u32) -> Option<Seconds> {
    for track in &sequence.timeline.tracks {
        let Some(index) = track.clip_index(clip_id) else {
            continue;
        };
        let start = track.start_of(index);
        let end = checked_add(&start, &track.segments[index].duration())?;
        let half = checked_div(&checked_sub(&end, &start)?, &Seconds::from_integer(2))?;
        return checked_add(&start, &half);
    }
    None
}

fn clamp_still_time(sequence: &Sequence, at: Seconds) -> Seconds {
    let zero = Seconds::from_integer(0);
    at.clamp(zero, sequence.last_frame())
}

fn quantize_still(sequence: &Sequence, at: Seconds) -> Option<(i64, Seconds)> {
    let frame_count = frame_edge(&sequence.timeline.end(), &effective_fps(sequence)).max(0);
    if frame_count <= 0 {
        return None;
    }
    let fps = effective_fps(sequence);
    let clamped = clamp_still_time(sequence, at);
    let num = i128::from(*clamped.numer()) * i128::from(*fps.numer());
    let den = i128::from(*clamped.denom()) * i128::from(*fps.denom());
    if den <= 0 || num < 0 {
        return None;
    }
    let frame = i64::try_from(num / den).ok()?.min(frame_count - 1);
    let time = frames_to_seconds(frame, fps)?;
    Some((frame, time))
}

fn build_contact_sheet(
    after: &Project,
    diff: &EvidenceDiff,
    stills: &[StillRef],
) -> Option<ContactSheetRef> {
    let sequence_id = stills
        .first()
        .map(|still| still.sequence)
        .or_else(|| diff.sequences.first().map(|diff| diff.sequence))?;
    let sequence = after.sequence(sequence_id)?;
    let end = sequence.timeline.end();
    if end <= Seconds::from_integer(0) {
        return None;
    }
    let mut times: Vec<Seconds> = stills
        .iter()
        .filter(|still| still.sequence == sequence_id)
        .map(|still| still.at)
        .collect();
    times.sort();
    let zero = Seconds::from_integer(0);
    let mut start = times.first().copied().unwrap_or(zero);
    let mut finish = times.last().copied().unwrap_or(end);
    if finish <= start {
        start = zero;
        finish = end;
    }
    Some(ContactSheetRef {
        sequence: sequence_id,
        start,
        end: finish.min(end),
        columns: CONTACT_SHEET_COLUMNS,
        timestamps: true,
    })
}

fn build_audio_summaries(
    before: &Project,
    after: &Project,
    diff: &EvidenceDiff,
) -> Vec<AudioSummaryRef> {
    diff.sequences
        .iter()
        .map(|sequence_diff| AudioSummaryRef {
            sequence: sequence_diff.sequence,
            before: before
                .sequence(sequence_diff.sequence)
                .map(|sequence| audio_snapshot(before, sequence)),
            after: after
                .sequence(sequence_diff.sequence)
                .map(|sequence| audio_snapshot(after, sequence)),
        })
        .take(MAX_EVIDENCE_AUDIO_SUMMARIES)
        .collect()
}

fn audio_snapshot(project: &Project, sequence: &Sequence) -> AudioSnapshot {
    let mut audio_tracks = 0;
    let mut audio_clips = 0;
    let mut has_audio = false;
    for track in &sequence.timeline.tracks {
        let clips: Vec<&crate::timeline::Clip> = track
            .segments
            .iter()
            .filter_map(|segment| match segment {
                Segment::Clip(clip) => Some(clip),
                _ => None,
            })
            .collect();
        match track.kind {
            TrackKind::Audio => {
                audio_tracks += 1;
                audio_clips += clips.len();
                if !track.muted && !clips.is_empty() {
                    has_audio = true;
                }
            }
            TrackKind::Video => {
                if !track.muted
                    && sequence.audio_source == AudioSource::Mix
                    && clips.iter().any(|clip| {
                        project
                            .asset(clip.asset)
                            .is_some_and(|asset| asset.probe.has_audio())
                    })
                {
                    has_audio = true;
                }
            }
        }
    }
    AudioSnapshot {
        duration: sequence.timeline.end(),
        has_audio,
        audio_source: sequence.audio_source,
        normalize: sequence.audio.normalize,
        fade_in: sequence.audio.fade_in,
        fade_out: sequence.audio.fade_out,
        audio_tracks,
        audio_clips,
    }
}

fn build_reports(
    after: &Project,
    diff: &EvidenceDiff,
    verdicts: &[ExpectationVerdict],
) -> Vec<ReportEvidenceRef> {
    let mut counts: BTreeMap<u32, usize> = BTreeMap::new();
    for verdict in verdicts {
        *counts.entry(verdict.sequence).or_default() += 1;
    }
    let mut candidates: Vec<u32> = diff
        .sequences
        .iter()
        .map(|sequence| sequence.sequence)
        .chain(counts.keys().copied())
        .collect();
    candidates.sort_unstable();
    candidates.dedup();
    candidates
        .into_iter()
        .filter_map(|sequence| {
            let scoped = sequence_clone(after, sequence)?;
            Some(ReportEvidenceRef {
                sequence,
                revision: after.revision,
                frame_count: planned_frames(&scoped),
                expectations: counts.get(&sequence).copied().unwrap_or(0),
            })
        })
        .take(MAX_EVIDENCE_REPORTS)
        .collect()
}
