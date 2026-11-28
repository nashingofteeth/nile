//! Logical media groups: ordered parts of already-pooled assets, and the
//! timeline → group → file time map built over them.

use std::collections::HashSet;
use std::path::PathBuf;

use super::id::next_id;
use super::{Project, ProjectError};
use crate::group::{MediaGroup, MediaPart};
use crate::time::{Seconds, format_seconds};
use crate::timemap::TimeMap;

impl Project {
    /// The media group with `id`, if any.
    pub fn group(&self, id: u32) -> Option<&MediaGroup> {
        self.groups.iter().find(|group| group.id == id)
    }

    /// Timeline → group time for one track/asset/group. The per-asset clip map
    /// is composed with the group's file→group map, so gaps in either axis and
    /// speed changes stay exact. A missing sequence, track or group is `None`.
    pub fn group_time_map(
        &self,
        sequence: u32,
        track: usize,
        group: u32,
        asset: u32,
    ) -> Result<TimeMap, ProjectError> {
        let sequence = self
            .sequence(sequence)
            .ok_or(ProjectError::SequenceNotFound(sequence))?;
        let track = sequence
            .timeline
            .track(track)
            .ok_or(ProjectError::TrackNotFound(track))?;
        let group = self
            .group(group)
            .ok_or(ProjectError::GroupNotFound(group))?;
        let timeline = TimeMap::from_track_for_asset(track, asset)?;
        let file = group.asset_map(asset)?;
        Ok(timeline.compose(&file)?)
    }

    /// Remove a media group by id, returning it.
    pub fn remove_group(&mut self, id: u32) -> Result<MediaGroup, ProjectError> {
        let annotations = self.group_annotation_usage(id);
        if !annotations.is_empty() {
            return Err(ProjectError::GroupInAnnotation(id, annotations));
        }
        let pos = self
            .groups
            .iter()
            .position(|group| group.id == id)
            .ok_or(ProjectError::GroupNotFound(id))?;
        Ok(self.groups.remove(pos))
    }

    /// The id the next [`Project::add_group`] will use.
    pub(super) fn next_group_id(&self) -> Result<u32, ProjectError> {
        next_id("group", self.groups.iter().map(|group| group.id))
    }

    /// Ordered parts for already-pooled `paths`: argument order, cumulative
    /// group starts, zero file offsets. One constructor for every caller
    /// (`nile import --group` and the EDL/OTIO importers), so the ingest paths
    /// cannot disagree. A repeated asset or an unknown duration is refused;
    /// the id in the error is the group that would have been created.
    pub fn group_parts(&self, paths: &[PathBuf]) -> Result<Vec<MediaPart>, ProjectError> {
        let id = self.next_group_id()?;
        let mut parts = Vec::with_capacity(paths.len());
        let mut start = Seconds::from_integer(0);
        let mut seen = HashSet::new();
        for (index, path) in paths.iter().enumerate() {
            let asset = self.asset_by_path(path).ok_or_else(|| {
                ProjectError::Group(
                    id,
                    format!("part {index}: {} is not pooled", path.display()),
                )
            })?;
            if !seen.insert(asset.id) {
                return Err(ProjectError::Group(
                    id,
                    format!("part {index}: {} is listed twice", path.display()),
                ));
            }
            let duration = asset.duration().ok_or_else(|| {
                ProjectError::Group(
                    id,
                    format!("part {index}: {} has no known duration", path.display()),
                )
            })?;
            parts.push(MediaPart {
                asset: asset.id,
                group_start: start,
                file_start: Seconds::from_integer(0),
                duration,
            });
            start += duration;
        }
        Ok(parts)
    }

    /// Add a logical media group and return its id.
    /// Model-only group creation. A front-end must add a `Document` wrapper
    /// that bumps the revision and records history before exposing this.
    pub fn add_group(
        &mut self,
        name: impl Into<String>,
        parts: Vec<MediaPart>,
    ) -> Result<u32, ProjectError> {
        let id = self.next_group_id()?;
        let group = MediaGroup::new(id, name, parts);
        self.validate_group(&group)?;
        self.groups.push(group);
        Ok(id)
    }

    pub(super) fn validate_group(&self, group: &MediaGroup) -> Result<(), ProjectError> {
        if group.parts.is_empty() {
            return Err(ProjectError::Group(group.id, "has no parts".to_string()));
        }
        let mut previous_end = Seconds::from_integer(0);
        let mut file_parts: Vec<(u32, Seconds, Seconds, usize)> = Vec::new();
        for (part_index, part) in group.parts.iter().enumerate() {
            let asset = self.asset(part.asset).ok_or_else(|| {
                ProjectError::Group(
                    group.id,
                    format!("part {part_index}: asset #{} is not pooled", part.asset),
                )
            })?;
            if part.group_start < Seconds::from_integer(0)
                || part.file_start < Seconds::from_integer(0)
                || part.duration <= Seconds::from_integer(0)
            {
                return Err(ProjectError::Group(
                    group.id,
                    format!("part {part_index}: invalid time or duration"),
                ));
            }
            let group_end = part.group_end().ok_or_else(|| {
                ProjectError::Group(group.id, format!("part {part_index}: group time overflow"))
            })?;
            let file_end = part.file_end().ok_or_else(|| {
                ProjectError::Group(group.id, format!("part {part_index}: file time overflow"))
            })?;
            if let Some(duration) = asset.duration()
                && file_end > duration
            {
                return Err(ProjectError::Group(
                    group.id,
                    format!(
                        "part {part_index}: reads to {} s past the {duration} s asset",
                        format_seconds(&file_end)
                    ),
                ));
            }
            if part_index > 0 && part.group_start < previous_end {
                return Err(ProjectError::Group(
                    group.id,
                    format!("part {part_index}: overlaps the previous part"),
                ));
            }
            previous_end = group_end;
            file_parts.push((part.asset, part.file_start, file_end, part_index));
        }
        file_parts.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
        for pair in file_parts.windows(2) {
            if pair[0].0 == pair[1].0 && pair[0].2 > pair[1].1 {
                return Err(ProjectError::Group(
                    group.id,
                    format!(
                        "parts {} and {} overlap in asset #{} file time",
                        pair[0].3, pair[1].3, pair[0].0
                    ),
                ));
            }
        }
        Ok(())
    }
}
