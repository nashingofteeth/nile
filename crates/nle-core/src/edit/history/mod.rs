//! Undo/redo history: what changed, how to invert it, and the sidecar that
//! carries both stacks across processes.
//!
//! `History::apply` (timeline) and the asset add/remove methods (pool) are
//! the only ways in: each snapshots the affected state before mutating and
//! records the before/after pair as a `Change`. Undo and redo verify the
//! live state against the recorded side and substitute the other.
//!
//! The data types live in `change`; applying and substituting live in
//! `apply`. This file owns the stacks, their sidecar, and the record methods.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::annotation::{Anchor, Annotation, AnnotationKind, reanchor_timeline};
use crate::media::RawProbe;
use crate::project::{AudioSettings, Project};
use crate::provenance::{Actor, Provenance};

use super::{EditError, HISTORY_VERSION, MAX_HISTORY};

mod apply;
mod change;

use apply::substitute;
pub use change::{
    AnnotationsChange, AssetChange, Atom, AudioChange, Change, GroupChange, MediaGroupsChange,
    TrackChange, TracksChange, UndoOutcome,
};
use change::{check_annotation_sequence, scoped_annotations};

/// Undo/redo stack of project changes. `apply` (timeline) and the asset
/// add/remove methods (pool) are the only ways in: each snapshots the
/// affected state before mutating and stores the before/after pair as a
/// `Change`. Undo and redo verify the live state against the recorded side
/// (segment id/frame for tracks, exact pool equality for assets) and
/// substitute the other.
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
        let (annotations_after, dropped) =
            reanchor_timeline(&before_annotations, &before, &project.timeline.tracks);
        project.replace_annotations(sequence, annotations_after.clone());
        if let Err(e) = project.validate() {
            project.timeline.tracks = before;
            project.replace_annotations(sequence, before_annotations);
            return Err(e.into());
        }
        self.warnings.extend(dropped);
        self.push_change(
            project,
            Change::Tracks(TracksChange {
                sequence,
                before,
                after: project.timeline.tracks.clone(),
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
        if let Err(e) = project.validate() {
            project.audio = before;
            return Err(e.into());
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

    pub(crate) fn clear_warnings(&mut self) {
        self.warnings.clear();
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
    }

    /// Close a batch and re-apply the depth cap. The newest group survives;
    /// only older entries are discarded.
    pub(crate) fn end_batch(&mut self) {
        self.defer_cap = false;
        self.trim();
    }

    /// Undo the newest change: move it to the redo stack and restore the
    /// project. A refused substitution leaves the project untouched.
    pub fn undo(&mut self, project: &mut Project) -> Result<UndoOutcome, EditError> {
        let change = self.done.last().ok_or(EditError::NothingToUndo)?.clone();
        let outcome = UndoOutcome {
            desc: change.desc().to_string(),
            playhead: change.playhead(),
            provenance: change.provenance().clone(),
        };
        // Snapshot the whole project so a refused substitution (the live
        // state no longer matches the recorded side) leaves it untouched.
        let snapshot = project.clone();
        if let Err(e) = substitute(project, &change, false) {
            *project = snapshot;
            return Err(e);
        }
        self.done.pop();
        self.undone.push(change);
        project.bump_revision();
        Ok(outcome)
    }

    /// Redo the newest undone change: move it back to the undo stack and
    /// apply it.
    pub fn redo(&mut self, project: &mut Project) -> Result<UndoOutcome, EditError> {
        let change = self.undone.last().ok_or(EditError::NothingToRedo)?.clone();
        let outcome = UndoOutcome {
            desc: change.desc().to_string(),
            playhead: change.playhead(),
            provenance: change.provenance().clone(),
        };
        let snapshot = project.clone();
        if let Err(e) = substitute(project, &change, true) {
            *project = snapshot;
            return Err(e);
        }
        self.undone.pop();
        self.done.push(change);
        project.bump_revision();
        Ok(outcome)
    }

    /// Wrap the newest `count` changes in one `Change::Group`, so a batch of
    /// actions undoes as a single step. The group's anchor is the caller's
    /// batch `from`; its provenance is the session's current actor.
    pub(crate) fn group_newest(
        &mut self,
        count: usize,
        desc: String,
        playhead: i64,
    ) -> Result<(), EditError> {
        if count < 2 || count > self.done.len() {
            return Err(EditError::History(format!(
                "cannot group {count} history entries"
            )));
        }
        let changes = self.done.split_off(self.done.len() - count);
        let provenance = self.provenance();
        self.done.push(Change::Group(GroupChange {
            changes,
            desc,
            playhead,
            provenance,
        }));
        Ok(())
    }

    /// Whether there is something to undo.
    pub fn can_undo(&self) -> bool {
        !self.done.is_empty()
    }

    /// Whether there is something to redo.
    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }

    /// Number of entries on the undo stack.
    pub fn depth(&self) -> usize {
        self.done.len()
    }

    /// A read-only snapshot of both stacks for review: newest applied first
    /// (`done` reversed), then the redo stack in redo order (`undone`
    /// reversed, so the next redo is first). `position` is 1-based within its
    /// own state; the stacks stay private, so this cannot be used to edit
    /// them.
    pub fn log(&self) -> Vec<HistoryEntry> {
        let done =
            self.done.iter().rev().enumerate().map(|(index, change)| {
                HistoryEntry::new(index + 1, HistoryEntryState::Done, change)
            });
        let undone =
            self.undone.iter().rev().enumerate().map(|(index, change)| {
                HistoryEntry::new(index + 1, HistoryEntryState::Undone, change)
            });
        done.chain(undone).collect()
    }

    /// Serializable snapshot of this stack's undo entries. Both stacks are
    /// stored: `nile redo` runs in its own process, so a session-only redo
    /// stack would make it permanently empty.
    pub fn state(&self) -> HistoryState {
        HistoryState {
            done: self.done.clone(),
            undone: self.undone.clone(),
        }
    }

    /// Rebuild a [`History`] from a snapshot, honouring the depth cap.
    pub fn restore(state: HistoryState) -> Self {
        let mut done = state.done;
        if done.len() > MAX_HISTORY {
            let excess = done.len() - MAX_HISTORY;
            done.drain(0..excess);
        }
        let mut undone = state.undone;
        if undone.len() > MAX_HISTORY {
            let excess = undone.len() - MAX_HISTORY;
            undone.drain(0..excess);
        }
        Self {
            done,
            undone,
            actor: Actor::Human,
            defer_cap: false,
            warnings: Vec::new(),
        }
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

    /// Drop every stack and remove the sidecar (a rebuild re-baselines).
    pub fn remove_sidecar(project_path: &Path) {
        let _ = std::fs::remove_file(Self::sidecar_path(project_path));
        let _ = std::fs::remove_file(crate::state::legacy_history_path(project_path));
    }

    /// Sidecar path for a project file (`nile.json` →
    /// `.nile/project-nile.json/history.json`). The histories live in the project's state
    /// directory so the whole set moves together.
    pub fn sidecar_path(project_path: &Path) -> PathBuf {
        crate::state::history_path(project_path)
    }

    /// Load a project's histories, copying an old adjacent sidecar into the
    /// state directory once if the new one does not exist yet.
    ///
    /// The adjacent copy is best-effort: `<stem>.history.json` predates the
    /// state key, so same-stem projects (`a.json` / `a.bak`) share one legacy
    /// source; each copies it into its own state directory on first load and
    /// the source is left in place.
    pub fn load_project(project_path: &Path) -> Result<Self, std::io::Error> {
        let path = Self::sidecar_path(project_path);
        match Self::load(&path) {
            Ok(histories) => Ok(histories),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let legacy = crate::state::legacy_history_path(project_path);
                if !legacy.exists() {
                    return Err(e);
                }
                let histories = Self::load(&legacy)?;
                let _ = histories.save(&path);
                Ok(histories)
            }
            Err(e) => Err(e),
        }
    }

    /// Atomic save to the sidecar file (crash can't corrupt it).
    pub fn save(&self, path: &Path) -> Result<(), std::io::Error> {
        let mut json = serde_json::to_string_pretty(&self.state())?;
        json.push('\n');
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(dir)?;
        let tmp = NamedTempFile::new_in(dir)?;
        tmp.as_file().write_all(json.as_bytes())?;
        tmp.persist(path).map_err(|e| e.error)?;
        Ok(())
    }

    /// Load a sidecar. Missing, corrupt or old-version file → error; use
    /// `Histories::default()` at the call site to start fresh.
    pub fn load(path: &Path) -> Result<Self, std::io::Error> {
        let text = std::fs::read_to_string(path)?;
        // Read the version before the body: a pre-v28 sidecar has no
        // `stacks`, and the refusal must name the version rather than fail
        // as a missing field.
        let probe: VersionProbe = serde_json::from_str(&text)
            .map_err(|e| std::io::Error::other(format!("corrupt history file: {e}")))?;
        if probe.version != HISTORY_VERSION {
            return Err(std::io::Error::other(format!(
                "history version {} unsupported (this build reads v{HISTORY_VERSION})",
                probe.version
            )));
        }
        let state: HistoriesState = serde_json::from_str(&text)
            .map_err(|e| std::io::Error::other(format!("corrupt history file: {e}")))?;
        Ok(Self::restore(state))
    }

    /// Serializable snapshot of every sequence's stacks, stamped with
    /// [`HISTORY_VERSION`].
    pub fn state(&self) -> HistoriesState {
        HistoriesState {
            version: HISTORY_VERSION,
            stacks: self
                .stacks
                .iter()
                .map(|(sequence, history)| (*sequence, history.state()))
                .collect(),
        }
    }

    /// Rebuild the set from a snapshot, restoring each sequence's cap.
    pub fn restore(state: HistoriesState) -> Self {
        let mut restored = Self::default();
        for (sequence, history) in state.stacks {
            restored.stacks.insert(sequence, History::restore(history));
        }
        restored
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

/// Only the version, so a pre-v28 sidecar (with no `stacks`) is refused by
/// version instead of failing as a missing field.
#[derive(serde::Deserialize)]
struct VersionProbe {
    version: u32,
}
