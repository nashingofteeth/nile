//! Undo/redo history: what changed, how to invert it, and the sidecar that
//! carries both stacks across processes.
//!
//! Every mutation routed through `History` is recorded: `apply` for a timeline batch,
//! and the asset add/remove, `edit_tracks`, media-group, annotation and
//! sequence-audio methods. Each snapshots the affected state before mutating
//! and records the before/after pair as a `Change`. Undo and redo verify the
//! live state against the recorded side and substitute the other.
//!
//! The data types live in `change`; applying and substituting live in
//! `apply`. This file owns the stacks, their sidecar, and the record methods.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::annotation::{Anchor, Annotation, AnnotationKind, reanchor_timeline};
use crate::media::RawProbe;
use crate::project::{AudioSettings, Project};
use crate::provenance::{Actor, Provenance};

use super::nested::check_nested_target_bounds;
use super::{EditError, HISTORY_VERSION, MAX_HISTORY};

mod apply;
mod change;
mod state;
mod undo;

use apply::substitute;
pub use change::{
    AnnotationsChange, AssetChange, Atom, AudioChange, Change, GroupChange, MediaGroupsChange,
    TrackChange, TracksChange, UndoOutcome,
};
use change::{check_annotation_sequence, scoped_annotations};

fn validate_history(project: &Project, sequence: u32, defer: bool) -> Result<(), EditError> {
    check_nested_target_bounds(project, sequence)?;
    let result = if defer {
        project.validate_without_annotations()
    } else {
        project.validate()
    };
    result.map_err(EditError::from)
}

/// Undo/redo stack of project changes. `apply` (timeline) and the asset,
/// track, group, annotation and audio setters are the ways in: each
/// snapshots the affected state before mutating and stores the before/after
/// pair as a `Change`. Undo and redo verify the live state against the
/// recorded side (exact segment snapshots for tracks, exact pool equality for
/// assets) and substitute the other.
#[derive(Debug, Default, Clone)]
pub struct History {
    done: Vec<Change>,
    undone: Vec<Change>,
    /// Session-only actor applied to new entries; the sidecar stores the
    /// actor on each change, not a current value.
    actor: Actor,
    /// Session-only: a batch keeps its changes contiguous even at the cap, so
    /// `depth()` counts what the batch produced. `end_batch` trims once.
    defer_cap: bool,
    /// Clamp notes from the most recent action(s), drained by the preview
    /// path. Session-only: the sidecar stores changes, not transient notes.
    warnings: Vec<String>,
    /// While an action batch is open, keep annotations exactly as they were
    /// instead of dropping dangling timeline anchors; the batch's final
    /// `Project::validate` then either sees a retarget or refuses with the
    /// annotation id and source/time.
    defer_annotations: bool,
    /// Changes pushed while a batch is open; survives a re-baseline so the
    /// batch still knows how many entries to group.
    batch_added: usize,
}

impl History {
    /// Remove `id` from the media pool and record it so undo restores it.
    /// `Project::remove_asset`'s guard refuses while any clip uses it; the
    /// before/after pool snapshots make the change symmetric.
    pub fn remove_asset(
        &mut self,
        project: &mut Project,
        id: u32,
        playhead: i64,
    ) -> Result<String, EditError> {
        let before = project.media.clone();
        let removed = project.remove_asset(id)?;
        let after = project.media.clone();
        let desc = format!("remove asset #{}", removed.id);
        self.push_change(
            project,
            Change::Assets(AssetChange {
                before,
                after,
                desc: desc.clone(),
                playhead,
                provenance: self.provenance(),
            }),
        );
        project.bump_revision();
        Ok(desc)
    }

    /// Record a whole-track-list edit (add / mute / remove): `edit` mutates
    /// the project and returns the description, and the track lists before
    /// and after are snapshotted — so undo restores the track *set*, not
    /// just its segments. A refused edit (the last video track, a bad
    /// index) leaves the project untouched.
    pub fn edit_tracks<F>(
        &mut self,
        project: &mut Project,
        playhead: i64,
        edit: F,
    ) -> Result<String, EditError>
    where
        F: FnOnce(&mut Project) -> Result<String, EditError>,
    {
        let sequence = project.active_id();
        let before = project.timeline.tracks.clone();
        let before_annotations = scoped_annotations(project, sequence);
        let desc = match edit(project) {
            Ok(desc) => desc,
            Err(e) => {
                project.timeline.tracks = before;
                return Err(e);
            }
        };
        // Reject a structurally invalid closure result before clamping: the
        // clamp repairs the master track's sync flag, so validating only
        // after it would turn a refused `track sync 1 off` into a silent
        // no-op. Reanchor first so dropping a referenced clip stays valid.
        let (reanchored, _) = if self.defer_annotations {
            (before_annotations.clone(), Vec::new())
        } else {
            reanchor_timeline(&before_annotations, &before, &project.timeline.tracks)
        };
        project.replace_annotations(sequence, reanchored);
        if let Err(e) = validate_history(project, sequence, self.defer_annotations) {
            project.timeline.tracks = before;
            project.replace_annotations(sequence, before_annotations);
            return Err(e);
        }
        // Every write path clamps clips to their media after the closure runs,
        // so the recorded `after` is the state undo restores and save cannot
        // repair a clip outside the stack.
        let notes = super::clamp::clamp_project(project);
        let (annotations_after, dropped) = if self.defer_annotations {
            (before_annotations.clone(), Vec::new())
        } else {
            reanchor_timeline(&before_annotations, &before, &project.timeline.tracks)
        };
        project.replace_annotations(sequence, annotations_after.clone());
        if let Err(e) = validate_history(project, sequence, self.defer_annotations) {
            project.timeline.tracks = before;
            project.replace_annotations(sequence, before_annotations);
            return Err(e);
        }
        let after = project.timeline.tracks.clone();
        self.warnings.extend(notes);
        self.warnings.extend(dropped);
        if after == before && annotations_after == before_annotations {
            // A closure that changed nothing must not consume an undo step or
            // clear the redo stack.
            return Ok(desc);
        }
        self.push_change(
            project,
            Change::Tracks(TracksChange {
                sequence,
                before,
                after,
                annotations_before: before_annotations,
                annotations_after,
                desc: desc.clone(),
                playhead,
                provenance: self.provenance(),
            }),
        );
        project.bump_revision();
        Ok(desc)
    }

    /// Add `path` to the pool and record it, so undo removes it again —
    /// refused, loudly, while a clip still uses it (`validate` catches
    /// that) or when the asset id space is exhausted. Returns the asset id and
    /// the description.
    pub fn add_asset(
        &mut self,
        project: &mut Project,
        path: PathBuf,
        probe: RawProbe,
        playhead: i64,
    ) -> Result<(u32, String), EditError> {
        let before = project.media.clone();
        let (id, _) = project.add_asset(path, probe)?;
        let after = project.media.clone();
        let desc = format!("import asset #{id}");
        // A path already in the pool changed nothing, so it records nothing:
        // an entry would make `u` consume a step and clear the redo stack.
        // `add_assets` and `resolve_annotation` skip their no-ops the same way
        // — the rule belongs here, not in every caller's dedup.
        if before == after {
            return Ok((id, desc));
        }
        self.push_change(
            project,
            Change::Assets(AssetChange {
                before,
                after,
                desc: desc.clone(),
                playhead,
                provenance: self.provenance(),
            }),
        );
        project.bump_revision();
        Ok((id, desc))
    }

    /// Add a batch of files to the pool as **one** undo step. An import often
    /// brings in several clips; undoing it should remove the whole batch, not
    /// require one `u` per file. Returns the new asset ids in insertion order.
    ///
    /// A failure mid-batch (an exhausted asset id space) restores the pool to
    /// its pre-batch state and records nothing, so no half-import survives.
    pub fn add_assets(
        &mut self,
        project: &mut Project,
        assets: Vec<(PathBuf, RawProbe)>,
        playhead: i64,
    ) -> Result<Vec<u32>, EditError> {
        let before = project.media.clone();
        let mut ids = Vec::new();
        for (path, probe) in assets {
            let (id, added) = match project.add_asset(path, probe) {
                Ok(added) => added,
                Err(error) => {
                    project.media = before;
                    return Err(error.into());
                }
            };
            if added {
                ids.push(id);
            }
        }
        if ids.is_empty() {
            return Ok(ids);
        }
        let desc = match ids.as_slice() {
            [id] => format!("import asset #{id}"),
            _ => format!("import {} assets", ids.len()),
        };
        self.push_change(
            project,
            Change::Assets(AssetChange {
                before,
                after: project.media.clone(),
                desc,
                playhead,
                provenance: self.provenance(),
            }),
        );
        project.bump_revision();
        Ok(ids)
    }

    /// Create a media group and record the group list so undo removes it.
    pub fn add_group(
        &mut self,
        project: &mut Project,
        name: impl Into<String>,
        parts: Vec<crate::group::MediaPart>,
        playhead: i64,
    ) -> Result<u32, EditError> {
        let before = project.groups.clone();
        let id = project.add_group(name, parts)?;
        let desc = format!("add media group #{id}");
        self.push_change(
            project,
            Change::MediaGroups(MediaGroupsChange {
                before,
                after: project.groups.clone(),
                desc,
                playhead,
                provenance: self.provenance(),
            }),
        );
        project.bump_revision();
        Ok(id)
    }

    /// Remove a media group and record the group list so undo restores it.
    pub fn remove_group(
        &mut self,
        project: &mut Project,
        id: u32,
        playhead: i64,
    ) -> Result<String, EditError> {
        let before = project.groups.clone();
        let removed = project.remove_group(id)?;
        let desc = format!("remove media group #{}", removed.id);
        self.push_change(
            project,
            Change::MediaGroups(MediaGroupsChange {
                before,
                after: project.groups.clone(),
                desc: desc.clone(),
                playhead,
                provenance: self.provenance(),
            }),
        );
        project.bump_revision();
        Ok(desc)
    }

    /// Add a source-anchored annotation and record the list.
    pub fn add_annotation(
        &mut self,
        project: &mut Project,
        sequence: u32,
        kind: AnnotationKind,
        anchor: Anchor,
        playhead: i64,
    ) -> Result<u32, EditError> {
        let before = project.annotations_for(sequence).cloned().collect();
        let id = project.add_annotation(sequence, kind, anchor, self.provenance())?;
        let desc = format!("add annotation #{id}");
        self.push_change(
            project,
            Change::Annotations(AnnotationsChange {
                sequence,
                before,
                after: project.annotations_for(sequence).cloned().collect(),
                desc,
                playhead,
                provenance: self.provenance(),
            }),
        );
        project.bump_revision();
        Ok(id)
    }

    /// Remove an annotation and record the list.
    pub fn remove_annotation(
        &mut self,
        project: &mut Project,
        sequence: u32,
        id: u32,
        playhead: i64,
    ) -> Result<String, EditError> {
        check_annotation_sequence(project, sequence, id)?;
        let before = project.annotations_for(sequence).cloned().collect();
        let removed = project.remove_annotation(id)?;
        let desc = format!("remove annotation #{}", removed.id);
        self.push_change(
            project,
            Change::Annotations(AnnotationsChange {
                sequence,
                before,
                after: project.annotations_for(sequence).cloned().collect(),
                desc: desc.clone(),
                playhead,
                provenance: self.provenance(),
            }),
        );
        project.bump_revision();
        Ok(desc)
    }

    /// Mark an annotation resolved. Resolving an already-resolved one is a
    /// no-op: it records nothing, so undo does not step through dead entries.
    pub fn resolve_annotation(
        &mut self,
        project: &mut Project,
        sequence: u32,
        id: u32,
        playhead: i64,
    ) -> Result<(String, bool), EditError> {
        check_annotation_sequence(project, sequence, id)?;
        let before: Vec<Annotation> = project.annotations_for(sequence).cloned().collect();
        if !project.resolve_annotation(id)? {
            return Ok((format!("annotation #{id} is already resolved"), false));
        }
        let desc = format!("resolve annotation #{id}");
        self.push_change(
            project,
            Change::Annotations(AnnotationsChange {
                sequence,
                before,
                after: project.annotations_for(sequence).cloned().collect(),
                desc: desc.clone(),
                playhead,
                provenance: self.provenance(),
            }),
        );
        project.bump_revision();
        Ok((desc, true))
    }

    /// Replace a note or marker's text and record the list. A no-op text
    /// change records nothing, so undo does not step through dead entries.
    pub fn retitle_annotation(
        &mut self,
        project: &mut Project,
        sequence: u32,
        id: u32,
        text: &str,
        playhead: i64,
    ) -> Result<(String, bool), EditError> {
        check_annotation_sequence(project, sequence, id)?;
        if matches!(
            project.annotation(id).map(|a| &a.kind),
            Some(crate::annotation::AnnotationKind::Expectation { .. })
        ) {
            return Err(EditError::AnnotationNotText(id));
        }
        let before: Vec<Annotation> = project.annotations_for(sequence).cloned().collect();
        if !project.retitle_annotation(id, text)? {
            return Ok((format!("annotation #{id} unchanged"), false));
        }
        let desc = format!("retitle annotation #{id}");
        self.push_change(
            project,
            Change::Annotations(AnnotationsChange {
                sequence,
                before,
                after: project.annotations_for(sequence).cloned().collect(),
                desc: desc.clone(),
                playhead,
                provenance: self.provenance(),
            }),
        );
        project.bump_revision();
        Ok((desc, true))
    }

    /// Replace an annotation's anchor and record the list. An unchanged
    /// anchor records nothing; an invalid one is refused before mutation.
    pub fn retarget_annotation(
        &mut self,
        project: &mut Project,
        sequence: u32,
        id: u32,
        anchor: Anchor,
        playhead: i64,
    ) -> Result<(String, bool), EditError> {
        check_annotation_sequence(project, sequence, id)?;
        let before: Vec<Annotation> = project.annotations_for(sequence).cloned().collect();
        if !project.retarget_annotation(id, anchor)? {
            return Ok((format!("annotation #{id} unchanged"), false));
        }
        let desc = format!("retarget annotation #{id}");
        self.push_change(
            project,
            Change::Annotations(AnnotationsChange {
                sequence,
                before,
                after: project.annotations_for(sequence).cloned().collect(),
                desc: desc.clone(),
                playhead,
                provenance: self.provenance(),
            }),
        );
        project.bump_revision();
        Ok((desc, true))
    }

    /// Set the active sequence's audio-post settings and record them. A no-op
    /// setting records nothing (no dead undo step); a refused one (a negative
    /// fade from a hand-edited file) leaves the sequence untouched.
    pub fn set_audio(
        &mut self,
        project: &mut Project,
        audio: AudioSettings,
        playhead: i64,
    ) -> Result<String, EditError> {
        let sequence = project.active_id();
        let before = project.audio;
        let desc = format!("sequence audio {}", audio.summary());
        if before == audio {
            return Ok(desc);
        }
        project.audio = audio;
        if let Err(e) = validate_history(project, sequence, false) {
            project.audio = before;
            return Err(e);
        }
        self.push_change(
            project,
            Change::Audio(AudioChange {
                sequence,
                before,
                after: audio,
                desc: desc.clone(),
                playhead,
                provenance: self.provenance(),
            }),
        );
        project.bump_revision();
        Ok(desc)
    }

    /// Set the actor recorded on subsequent changes.
    pub fn set_actor(&mut self, actor: Actor) {
        self.actor = actor;
    }

    /// Defer annotation dropping/validation for an in-flight action batch.
    pub(crate) fn set_defer_annotations(&mut self, defer: bool) {
        self.defer_annotations = defer;
    }

    /// Whether a multi-action batch is deferring annotation validation.
    pub(crate) fn defers_annotations(&self) -> bool {
        self.defer_annotations
    }

    pub(crate) fn clear_warnings(&mut self) {
        self.warnings.clear();
    }

    pub(crate) fn extend_warnings(&mut self, warnings: impl IntoIterator<Item = String>) {
        self.warnings.extend(warnings);
    }

    pub(crate) fn restore_warnings(&mut self, warnings: Vec<String>) {
        self.warnings = warnings;
    }

    pub(crate) fn batch_len(&self) -> usize {
        self.batch_added
    }

    pub(crate) fn drain_warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.warnings)
    }

    /// The actor recorded on new entries.
    pub fn actor(&self) -> &Actor {
        &self.actor
    }

    fn provenance(&self) -> Provenance {
        Provenance::now(&self.actor)
    }

    /// Push onto `done`, clear redo, and enforce the depth cap unless a
    /// batch is open.
    ///
    /// The manual-edit count is bumped here, from the change's own sequence,
    /// so a new write cannot record an edit and forget the counter — the
    /// failure that let a note-only derived copy regenerate silently. Undo
    /// and redo restore a recorded change and do not pass through here, so
    /// they leave the count alone.
    fn push_change(&mut self, project: &mut Project, change: Change) {
        if let Some(sequence) = change.sequence() {
            project.bump_manual_edits_on(sequence);
        }
        self.done.push(change);
        if self.defer_cap {
            self.batch_added += 1;
        }
        self.undone.clear();
        if !self.defer_cap {
            self.trim();
        }
    }

    fn trim(&mut self) {
        if self.done.len() > MAX_HISTORY {
            let excess = self.done.len() - MAX_HISTORY;
            self.done.drain(0..excess);
        }
    }

    /// Keep every change a batch records until it can be grouped, even when
    /// the stack is already at `MAX_HISTORY`.
    pub(crate) fn begin_batch(&mut self) {
        self.defer_cap = true;
        self.batch_added = 0;
    }

    /// Close a batch and re-apply the depth cap. The newest group survives;
    /// only older entries are discarded.
    pub(crate) fn end_batch(&mut self) {
        self.defer_cap = false;
        self.batch_added = 0;
        self.trim();
    }
}

/// Every sequence's undo stack, keyed by sequence id. Undo is a session
/// action against the active sequence, so keeping the stacks apart is what
/// stops it from replaying a change recorded against another timeline.
#[derive(Debug, Default, Clone)]
pub struct Histories {
    stacks: BTreeMap<u32, History>,
    /// Session-only actor applied to new entries in every stack.
    actor: Actor,
}

impl Histories {
    /// A set holding one sequence's stack; other sequences start empty.
    pub fn from_history(sequence: u32, history: History) -> Self {
        let mut stacks = BTreeMap::new();
        stacks.insert(sequence, history);
        Self {
            stacks,
            actor: Actor::Human,
        }
    }

    /// Make sure `sequence` has a stack (an untouched sequence starts empty).
    pub fn ensure(&mut self, sequence: u32) {
        if !self.stacks.contains_key(&sequence) {
            let mut history = History::default();
            history.set_actor(self.actor.clone());
            self.stacks.insert(sequence, history);
        }
    }

    /// The stack for `sequence`, if it exists.
    pub fn get(&self, sequence: u32) -> Option<&History> {
        self.stacks.get(&sequence)
    }

    /// The stack for `sequence`, created on first use.
    pub fn get_mut(&mut self, sequence: u32) -> &mut History {
        self.ensure(sequence);
        self.stacks.get_mut(&sequence).expect("just ensured")
    }

    /// Install `history` as the stack for `sequence`.
    pub fn set(&mut self, sequence: u32, history: History) {
        self.stacks.insert(sequence, history);
    }

    /// Drop a removed sequence's stack. A removed timeline has no undo steps,
    /// so the next save writes a sidecar without it.
    pub fn remove(&mut self, sequence: u32) {
        self.stacks.remove(&sequence);
    }

    /// Replace `sequence`'s stack with an empty one, keeping the session
    /// actor. Used by whole-sequence writes (regeneration) that are not
    /// undoable and must not leave entries recorded against the old timeline.
    pub fn reset(&mut self, sequence: u32) {
        let mut history = History::default();
        history.set_actor(self.actor.clone());
        self.stacks.insert(sequence, history);
    }

    /// Clamp every sequence's recorded snapshots to `project`'s media and
    /// frame grid, re-anchoring recorded timeline annotations. A stack whose
    /// snapshot cannot be clamped without dropping a segment is reset because
    /// it no longer describes the saved timeline.
    pub fn clamp_snapshots(&mut self, project: &Project) {
        let ids: Vec<u32> = self.stacks.keys().copied().collect();
        let mut canonical = project.clone();
        for id in ids {
            if canonical.select_sequence(id).is_err() {
                continue;
            }
            let fps = canonical.fps;
            let ok = match self.stacks.get_mut(&id) {
                Some(history) => history.clamp_snapshots(&canonical, fps),
                None => continue,
            };
            if !ok {
                self.reset(id);
            }
        }
    }

    /// Set the actor on every existing stack and on future ones.
    pub fn set_actor(&mut self, actor: Actor) {
        self.actor = actor.clone();
        for history in self.stacks.values_mut() {
            history.set_actor(actor.clone());
        }
    }

    /// The session actor carried into newly created stacks.
    pub fn actor(&self) -> &Actor {
        &self.actor
    }
}

/// Which stack a [`HistoryEntry`] came from. The wire spelling is
/// `snake_case` (`done`/`undone`); a view may label the redo half "redo".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryEntryState {
    /// An applied change, newest first.
    Done,
    /// An undone change, in redo order (the next redo first).
    Undone,
}

/// One row of the read-only history log. Derived from a [`Change`] on every
/// call: the stored stacks are not exposed, so a view can display history
/// without gaining a write path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    /// 1-based position within this entry's own stack.
    pub position: usize,
    /// Whether the change is applied or waiting to be redone.
    pub state: HistoryEntryState,
    /// The change's human description.
    pub desc: String,
    /// Who recorded the change and when.
    pub provenance: Provenance,
    /// The timeline frame the change was made from.
    pub playhead: i64,
}

impl HistoryEntry {
    fn new(position: usize, state: HistoryEntryState, change: &Change) -> Self {
        Self {
            position,
            state,
            desc: change.desc().to_string(),
            provenance: change.provenance().clone(),
            playhead: change.playhead(),
        }
    }
}

/// Serializable snapshot of one sequence's undo stacks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryState {
    /// Undoable entries, oldest first.
    pub done: Vec<Change>,
    /// Redoable entries, oldest first.
    pub undone: Vec<Change>,
}

/// The sidecar file: every sequence's undo stack together. Both stacks per
/// sequence persist so `nile undo` / `nile redo` work across processes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoriesState {
    /// Sidecar format version; must equal [`HISTORY_VERSION`].
    pub version: u32,
    /// One stack pair per sequence id.
    pub stacks: BTreeMap<u32, HistoryState>,
}
