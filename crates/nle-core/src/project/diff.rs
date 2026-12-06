//! Structural before/after diff for previews.
//!
//! `Project::diff` compares settings, track topology and the media pool, and
//! ignores `revision`/`playhead`, which are session bookkeeping rather than
//! the edit's content.

use serde::{Deserialize, Serialize};

use super::{Asset, Project};
use crate::annotation::Annotation;

/// A structural before/after diff for previews. Actions cannot add or
/// remove a sequence today, but the fields keep the type useful if they do.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ProjectDiff {
    /// Sequences present before and after that changed.
    pub sequences: Vec<SequenceDiff>,
    /// Ids of sequences added.
    pub sequences_added: Vec<u32>,
    /// Ids of sequences removed.
    pub sequences_removed: Vec<u32>,
    /// Ids of assets added to the pool.
    pub assets_added: Vec<u32>,
    /// Ids of assets removed from the pool.
    pub assets_removed: Vec<u32>,
    /// Ids of assets whose path or probe changed.
    pub assets_changed: Vec<u32>,
    /// Ids of annotations added.
    pub annotations_added: Vec<u32>,
    /// Ids of annotations removed.
    pub annotations_removed: Vec<u32>,
    /// Ids of annotations whose content changed.
    pub annotations_changed: Vec<u32>,
}

impl ProjectDiff {
    /// Whether nothing changed at all.
    pub fn is_empty(&self) -> bool {
        self.sequences.is_empty()
            && self.sequences_added.is_empty()
            && self.sequences_removed.is_empty()
            && self.assets_added.is_empty()
            && self.assets_removed.is_empty()
            && self.assets_changed.is_empty()
            && self.annotations_added.is_empty()
            && self.annotations_removed.is_empty()
            && self.annotations_changed.is_empty()
    }
}

/// One sequence that changed. Only differing tracks are listed, and added or
/// removed tracks are reported by index.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SequenceDiff {
    /// The sequence's id.
    pub id: u32,
    /// Name, fps, video, audio, fit, audio-source or export-preset settings
    /// changed.
    pub settings_changed: bool,
    /// 0-based indices of tracks added at the end.
    pub tracks_added: Vec<usize>,
    /// 0-based indices of tracks removed from the end.
    pub tracks_removed: Vec<usize>,
    /// Tracks changed in place.
    pub tracks: Vec<TrackDiff>,
}

/// One track whose kind, mute flag, or segments changed.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TrackDiff {
    /// 0-based index of the track in the sequence.
    pub index: usize,
    /// Segment count before the change.
    pub before_segments: usize,
    /// Segment count after the change.
    pub after_segments: usize,
    /// The segment list changed.
    pub segments_changed: bool,
    /// The track kind changed.
    pub kind_changed: bool,
    /// The mute flag changed.
    pub muted_changed: bool,
}

impl Project {
    /// Compare two project snapshots for `action.preview`. The comparison is
    /// structural: sequence settings, track topology/mute/kind, and the media
    /// pool. It deliberately ignores `revision` and `playhead`, which are
    /// session bookkeeping rather than the edit's content.
    pub fn diff(&self, after: &Project) -> ProjectDiff {
        let mut diff = ProjectDiff::default();
        for before in &self.sequences {
            match after.sequence(before.id) {
                Some(after) => {
                    let mut sequence = SequenceDiff {
                        id: before.id,
                        settings_changed: before.name != after.name
                            || before.fps != after.fps
                            || before.video != after.video
                            || before.audio != after.audio
                            || before.fit != after.fit
                            || before.audio_source != after.audio_source
                            || before.export_preset != after.export_preset,
                        ..Default::default()
                    };
                    let before_tracks = &before.timeline.tracks;
                    let after_tracks = &after.timeline.tracks;
                    let common = before_tracks.len().min(after_tracks.len());
                    for i in 0..common {
                        let b = &before_tracks[i];
                        let a = &after_tracks[i];
                        if b != a {
                            sequence.tracks.push(TrackDiff {
                                index: i,
                                before_segments: b.segments.len(),
                                after_segments: a.segments.len(),
                                segments_changed: b.segments != a.segments,
                                kind_changed: b.kind != a.kind,
                                muted_changed: b.muted != a.muted,
                            });
                        }
                    }
                    sequence.tracks_removed.extend(common..before_tracks.len());
                    sequence.tracks_added.extend(common..after_tracks.len());
                    if sequence.settings_changed
                        || !sequence.tracks_added.is_empty()
                        || !sequence.tracks_removed.is_empty()
                        || !sequence.tracks.is_empty()
                    {
                        diff.sequences.push(sequence);
                    }
                }
                None => diff.sequences_removed.push(before.id),
            }
        }
        for after in &after.sequences {
            if self.sequence(after.id).is_none() {
                diff.sequences_added.push(after.id);
            }
        }

        let before_assets: std::collections::BTreeMap<u32, &Asset> =
            self.media.iter().map(|a| (a.id, a)).collect();
        let after_assets: std::collections::BTreeMap<u32, &Asset> =
            after.media.iter().map(|a| (a.id, a)).collect();
        for (id, asset) in &before_assets {
            match after_assets.get(id) {
                Some(after) if *asset != *after => diff.assets_changed.push(*id),
                Some(_) => {}
                None => diff.assets_removed.push(*id),
            }
        }
        for id in after_assets.keys() {
            if !before_assets.contains_key(id) {
                diff.assets_added.push(*id);
            }
        }

        let before_annotations: std::collections::BTreeMap<u32, &Annotation> =
            self.annotations.iter().map(|a| (a.id, a)).collect();
        let after_annotations: std::collections::BTreeMap<u32, &Annotation> =
            after.annotations.iter().map(|a| (a.id, a)).collect();
        for (id, annotation) in &before_annotations {
            match after_annotations.get(id) {
                Some(after) if *annotation != *after => diff.annotations_changed.push(*id),
                Some(_) => {}
                None => diff.annotations_removed.push(*id),
            }
        }
        for id in after_annotations.keys() {
            if !before_annotations.contains_key(id) {
                diff.annotations_added.push(*id);
            }
        }
        diff
    }
}
