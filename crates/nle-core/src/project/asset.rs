//! The shared media pool: add, look up, measure usage and remove assets.
//!
//! Usage is counted across every sequence's clips and transitions, and from
//! media-group parts and annotation selectors, so `remove_asset` can refuse
//! rather than strand a reference.

use std::path::{Path, PathBuf};

use super::id::next_id;
use super::{Asset, Project, ProjectError};
use crate::media::RawProbe;
use crate::timeline::Segment;

impl Project {
    /// Add an asset, or return the existing one. Returns `(id, was_new)`.
    ///
    /// The pool is an id family like any other: `u32::MAX` is reserved, so a
    /// pool already holding `u32::MAX - 1` refuses a new asset with
    /// [`ProjectError::IdExhausted`] instead of wrapping, saturating or
    /// panicking. A path already pooled is still a successful no-op.
    pub fn add_asset(
        &mut self,
        path: PathBuf,
        probe: RawProbe,
    ) -> Result<(u32, bool), ProjectError> {
        if let Some(a) = self.media.iter().find(|a| a.path == path) {
            return Ok((a.id, false));
        }
        let id = self.next_asset_id()?;
        self.media.push(Asset { id, path, probe });
        Ok((id, true))
    }

    /// The pooled asset with `id`, if any.
    pub fn asset(&self, id: u32) -> Option<&Asset> {
        self.media.iter().find(|a| a.id == id)
    }

    /// The pooled asset at `path`, if any. Paths are compared exactly.
    pub fn asset_by_path(&self, path: &Path) -> Option<&Asset> {
        self.media.iter().find(|a| a.path == path)
    }

    /// `(sequence id, segment id)` pairs for every clip or transition that
    /// references asset `id`. Segment ids are only unique within a sequence,
    /// so protocol clients need the qualifier.
    pub fn asset_usage_scoped(&self, id: u32) -> Vec<(u32, u32)> {
        let mut used = Vec::new();
        for sequence in &self.sequences {
            for track in &sequence.timeline.tracks {
                for segment in &track.segments {
                    match segment {
                        Segment::Clip(c) if c.asset == id => used.push((sequence.id, c.id)),
                        // A transition owns its source spans, so it uses the
                        // asset too — otherwise `remove_asset` would drop it
                        // out from under the transition.
                        Segment::Transition(t)
                            if t.a.asset() == Some(id) || t.b.asset() == Some(id) =>
                        {
                            used.push((sequence.id, t.id));
                        }
                        _ => {}
                    }
                }
            }
        }
        used
    }

    /// Segment ids across every sequence that reference asset `id`. Flat
    /// because the in-model consumers (`remove_asset`, the TUI) only need to
    /// know whether anything uses it.
    pub fn asset_usage(&self, id: u32) -> Vec<u32> {
        self.asset_usage_scoped(id)
            .into_iter()
            .map(|(_, segment)| segment)
            .collect()
    }

    /// Group ids that reference asset `id`.
    pub fn asset_group_usage(&self, id: u32) -> Vec<u32> {
        self.groups
            .iter()
            .filter(|group| group.parts.iter().any(|part| part.asset == id))
            .map(|group| group.id)
            .collect()
    }

    /// Remove an asset from the pool. Refuses while any clip or media group
    /// references it (the caller lists the clips/groups); nothing is silently
    /// left dangling.
    pub fn remove_asset(&mut self, id: u32) -> Result<Asset, ProjectError> {
        let used = self.asset_usage(id);
        if !used.is_empty() {
            return Err(ProjectError::AssetInUse(id, used));
        }
        let groups = self.asset_group_usage(id);
        if !groups.is_empty() {
            return Err(ProjectError::AssetInGroup(id, groups));
        }
        let annotations = self.asset_annotation_usage(id);
        if !annotations.is_empty() {
            return Err(ProjectError::AssetInAnnotation(id, annotations));
        }
        let pos = self
            .media
            .iter()
            .position(|a| a.id == id)
            .ok_or(ProjectError::AssetNotFound(id))?;
        Ok(self.media.remove(pos))
    }

    pub(super) fn next_asset_id(&self) -> Result<u32, ProjectError> {
        next_id("asset", self.media.iter().map(|a| a.id))
    }
}
