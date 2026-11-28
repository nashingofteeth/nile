//! Pool and annotation writes: each one records through the active
//! sequence's history, with whole-batch rollback where several steps make one
//! undo entry.

use super::Document;
use crate::annotation::{Anchor, AnnotationKind};
use crate::edit::EditError;
use crate::project::{AudioSettings, Project};

impl Document {
    /// Add one asset to the pool as an undoable step.
    pub fn add_asset(
        &mut self,
        path: std::path::PathBuf,
        report: crate::media::RawProbe,
        playhead: i64,
    ) -> Result<(u32, String), EditError> {
        let active = self.project.active_id();
        self.histories
            .get_mut(active)
            .add_asset(&mut self.project, path, report, playhead)
    }

    /// Add a batch of files as one undo entry (a picker or CLI import).
    pub fn add_assets(
        &mut self,
        assets: Vec<(std::path::PathBuf, crate::media::RawProbe)>,
        playhead: i64,
    ) -> Result<Vec<u32>, EditError> {
        let active = self.project.active_id();
        self.histories
            .get_mut(active)
            .add_assets(&mut self.project, assets, playhead)
    }

    /// Remove a media group as an undoable step.
    pub fn remove_group(&mut self, id: u32, playhead: i64) -> Result<String, EditError> {
        let active = self.project.active_id();
        self.histories
            .get_mut(active)
            .remove_group(&mut self.project, id, playhead)
    }

    /// Add an annotation to the active sequence.
    pub fn add_annotation(
        &mut self,
        kind: AnnotationKind,
        anchor: Anchor,
        playhead: i64,
    ) -> Result<u32, EditError> {
        let active = self.project.active_id();
        self.histories.get_mut(active).add_annotation(
            &mut self.project,
            active,
            kind,
            anchor,
            playhead,
        )
    }

    /// Remove an annotation as an undoable step.
    pub fn remove_annotation(&mut self, id: u32, playhead: i64) -> Result<String, EditError> {
        let active = self.project.active_id();
        self.histories
            .get_mut(active)
            .remove_annotation(&mut self.project, active, id, playhead)
    }

    /// Mark an annotation resolved as an undoable step; returns its label and
    /// whether the state actually changed.
    pub fn resolve_annotation(
        &mut self,
        id: u32,
        playhead: i64,
    ) -> Result<(String, bool), EditError> {
        let active = self.project.active_id();
        self.histories
            .get_mut(active)
            .resolve_annotation(&mut self.project, active, id, playhead)
    }

    /// Add assets and a media group as one undo step. `files` is the full
    /// ordered part list (existing assets are allowed); any failure restores
    /// the project and every history stack, so the asset batch is rolled back
    /// with the group.
    pub fn add_assets_with_group(
        &mut self,
        assets: Vec<(std::path::PathBuf, crate::media::RawProbe)>,
        playhead: i64,
        name: impl Into<String>,
        files: Vec<std::path::PathBuf>,
    ) -> Result<(Vec<u32>, u32), EditError> {
        let project = self.project.clone();
        let histories = self.histories.clone();
        let result = self.add_assets_with_group_inner(assets, playhead, name, files);
        if result.is_err() {
            self.project = project;
            self.histories = histories;
        }
        result
    }

    /// The fallible body; [`Self::add_assets_with_group`] owns the rollback so
    /// every early return restores both snapshots.
    fn add_assets_with_group_inner(
        &mut self,
        assets: Vec<(std::path::PathBuf, crate::media::RawProbe)>,
        playhead: i64,
        name: impl Into<String>,
        files: Vec<std::path::PathBuf>,
    ) -> Result<(Vec<u32>, u32), EditError> {
        let active = self.project.active_id();
        let depth = self.depth();
        self.histories.get_mut(active).begin_batch();
        let ids = self
            .histories
            .get_mut(active)
            .add_assets(&mut self.project, assets, playhead)?;
        let parts = self.project.group_parts(&files)?;
        let group =
            self.histories
                .get_mut(active)
                .add_group(&mut self.project, name, parts, playhead)?;
        let added = self.depth().saturating_sub(depth);
        if added > 1 {
            let desc = format!("batch: import {} asset(s) + group #{group}", ids.len());
            self.histories
                .get_mut(active)
                .group_newest(added, desc, playhead)?;
        }
        self.histories.get_mut(active).end_batch();
        Ok((ids, group))
    }

    /// Remove an asset from the pool as an undoable step.
    pub fn remove_asset(&mut self, id: u32, playhead: i64) -> Result<String, EditError> {
        let active = self.project.active_id();
        self.histories
            .get_mut(active)
            .remove_asset(&mut self.project, id, playhead)
    }

    /// Apply a whole-track-list edit as one undoable change. `edit` must
    /// return a description; a failure leaves the project and stacks as they
    /// were.
    pub fn edit_tracks<F>(&mut self, playhead: i64, edit: F) -> Result<String, EditError>
    where
        F: FnOnce(&mut Project) -> Result<String, EditError>,
    {
        let active = self.project.active_id();
        self.histories
            .get_mut(active)
            .edit_tracks(&mut self.project, playhead, edit)
    }

    /// Set the active sequence's audio-post settings, recording one undo step.
    pub fn set_audio(&mut self, audio: AudioSettings, playhead: i64) -> Result<String, EditError> {
        let active = self.project.active_id();
        self.histories
            .get_mut(active)
            .set_audio(&mut self.project, audio, playhead)
    }
}
