//! Undo/redo history: what changed, how to invert it, and the sidecar that
//! carries both stacks across processes.
//!
//! `History::apply` (timeline) and the asset add/remove methods (pool) are
//! the only ways in: each snapshots the affected state before mutating and
//! records the before/after pair as a `Change`. Undo and redo verify the
//! live state against the recorded side and substitute the other.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::annotation::{Anchor, Annotation, AnnotationKind, reanchor_timeline};
use crate::group::MediaGroup;
use crate::media::RawProbe;
use crate::project::{Asset, AudioSettings, Project};
use crate::provenance::{Actor, Provenance};
use crate::time::Seconds;
use crate::timeline::{
    Clip, Effect, Gap, Segment, Track, Transition, TransitionKind, TransitionSource,
};

use super::clamp::clamp_project;
use super::util::video_track_index;
use super::{Batch, EditError, EditOp, HISTORY_VERSION, MAX_HISTORY};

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
    /// Apply `batch` (records `playhead` — the timeline frame the edit was
    /// made from — so undo/redo can return there).
    pub fn apply(
        &mut self,
        project: &mut Project,
        batch: Batch,
        playhead: i64,
    ) -> Result<(), EditError> {
        if batch.ops.is_empty() {
            project.validate()?;
            return Ok(());
        }
        // A sync ripple edits several tracks at once. Snapshot the whole track
        // list (the same shape as track add/mute/rm), so one undo restores
        // every shifted track together.
        let sequence = project.active_id();
        let before_annotations = scoped_annotations(project, sequence);
        let touched = batch_tracks(&batch);
        if touched.len() > 1 {
            let before = project.timeline.tracks.clone();
            if let Err(e) = apply_batch(project, &batch.ops) {
                project.timeline.tracks = before;
                return Err(e);
            }
            let notes = clamp_project(project);
            let (annotations_after, dropped) =
                reanchor_timeline(&before_annotations, &before, &project.timeline.tracks);
            project.replace_annotations(sequence, annotations_after.clone());
            if let Err(e) = project.validate() {
                project.timeline.tracks = before;
                project.replace_annotations(sequence, before_annotations);
                return Err(e.into());
            }
            self.warnings.extend(notes);
            self.warnings.extend(dropped);
            self.push_change(Change::Tracks(TracksChange {
                sequence,
                before,
                after: project.timeline.tracks.clone(),
                annotations_before: before_annotations,
                annotations_after,
                desc: batch.desc,
                playhead,
                provenance: self.provenance(),
            }));
            project.bump_revision();
            project.bump_manual_edits();
            return Ok(());
        }
        let track = batch_track(&batch, project)?;
        let before_tracks =
            has_timeline_anchors(&before_annotations).then(|| project.timeline.tracks.clone());
        let before = snapshot_track(&project.timeline.tracks[track]);
        let saved = project.timeline.tracks[track].segments.clone();
        // Clamp before snapshotting: the recorded `after` must be the state
        // undo restores, so a batch can never leave a clip reading past EOF
        // or a sub-frame sliver behind.
        if let Err(e) = apply_batch(project, &batch.ops) {
            project.timeline.tracks[track].segments = saved;
            return Err(e);
        }
        let notes = clamp_project(project);
        let (annotations_after, dropped) = match &before_tracks {
            Some(tracks) => {
                reanchor_timeline(&before_annotations, tracks, &project.timeline.tracks)
            }
            None => (before_annotations.clone(), Vec::new()),
        };
        project.replace_annotations(sequence, annotations_after.clone());
        if let Err(e) = project.validate() {
            project.timeline.tracks[track].segments = saved;
            project.replace_annotations(sequence, before_annotations);
            return Err(e.into());
        }
        self.warnings.extend(notes);
        self.warnings.extend(dropped);
        let after = snapshot_track(&project.timeline.tracks[track]);
        self.push_change(Change::Track(TrackChange {
            sequence,
            track,
            start_frame: 0,
            before,
            after,
            annotations_before: before_annotations,
            annotations_after,
            desc: batch.desc,
            playhead,
            provenance: self.provenance(),
        }));
        project.bump_revision();
        project.bump_manual_edits();
        Ok(())
    }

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
        self.push_change(Change::Assets(AssetChange {
            before,
            after,
            desc: desc.clone(),
            playhead,
            provenance: self.provenance(),
        }));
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
        self.push_change(Change::Tracks(TracksChange {
            sequence,
            before,
            after: project.timeline.tracks.clone(),
            annotations_before: before_annotations,
            annotations_after,
            desc: desc.clone(),
            playhead,
            provenance: self.provenance(),
        }));
        project.bump_revision();
        project.bump_manual_edits();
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
        self.push_change(Change::Assets(AssetChange {
            before,
            after,
            desc: desc.clone(),
            playhead,
            provenance: self.provenance(),
        }));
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
        self.push_change(Change::Assets(AssetChange {
            before,
            after: project.media.clone(),
            desc,
            playhead,
            provenance: self.provenance(),
        }));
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
        self.push_change(Change::MediaGroups(MediaGroupsChange {
            before,
            after: project.groups.clone(),
            desc,
            playhead,
            provenance: self.provenance(),
        }));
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
        self.push_change(Change::MediaGroups(MediaGroupsChange {
            before,
            after: project.groups.clone(),
            desc: desc.clone(),
            playhead,
            provenance: self.provenance(),
        }));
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
        self.push_change(Change::Annotations(AnnotationsChange {
            sequence,
            before,
            after: project.annotations_for(sequence).cloned().collect(),
            desc,
            playhead,
            provenance: self.provenance(),
        }));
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
        self.push_change(Change::Annotations(AnnotationsChange {
            sequence,
            before,
            after: project.annotations_for(sequence).cloned().collect(),
            desc: desc.clone(),
            playhead,
            provenance: self.provenance(),
        }));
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
        self.push_change(Change::Annotations(AnnotationsChange {
            sequence,
            before,
            after: project.annotations_for(sequence).cloned().collect(),
            desc: desc.clone(),
            playhead,
            provenance: self.provenance(),
        }));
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
        self.push_change(Change::Audio(AudioChange {
            sequence,
            before,
            after: audio,
            desc: desc.clone(),
            playhead,
            provenance: self.provenance(),
        }));
        project.bump_revision();
        project.bump_manual_edits();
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
    fn push_change(&mut self, change: Change) {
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
    /// `.nile/nile/history.json`). The histories live in the project's state
    /// directory so the whole set moves together.
    pub fn sidecar_path(project_path: &Path) -> PathBuf {
        crate::state::history_path(project_path)
    }

    /// Load a project's histories, copying an old adjacent sidecar into the
    /// state directory once if the new one does not exist yet.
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
        let state: HistoriesState = serde_json::from_str(&text)
            .map_err(|e| std::io::Error::other(format!("corrupt history file: {e}")))?;
        if state.version != HISTORY_VERSION {
            return Err(std::io::Error::other(format!(
                "history version {} unsupported (this build reads v{HISTORY_VERSION})",
                state.version
            )));
        }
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

/// One timeline segment, snapshotted for the undo stack. Clips are located
/// by segment id (robust to index shifts) and carry their **exact** source
/// times and speed, so undo/redo restores the clip bit-for-bit. (The old
/// frame-count form quantized source seconds to the project fps, which
/// perturbed speed-changed clips on every undo until sub-frame slivers
/// appeared and a zero-frame span failed validation.)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Atom {
    /// A clip, located by its segment id.
    Clip {
        /// Segment id, stable across index shifts.
        id: u32,
        /// Id of the pooled asset.
        asset: u32,
        /// Source in-point in exact seconds.
        #[serde(with = "crate::time::rational_ser")]
        asset_in: Seconds,
        /// Source out-point in exact seconds.
        #[serde(with = "crate::time::rational_ser")]
        asset_out: Seconds,
        /// Playback speed as a reduced fraction; `1/1` is normal. Rational
        /// (via `rational_ser`, like every other time here) so undo/redo is
        /// exact — and so a corrupt sidecar is rejected at parse time
        /// instead of panicking inside `Ratio::new` on a zero denominator.
        #[serde(with = "crate::time::rational_ser")]
        speed: Seconds,
        /// Per-clip effects, so undo/redo restores them bit-for-bit.
        effects: Vec<Effect>,
    },
    /// Empty space of `duration`.
    Gap {
        /// Length of the gap in exact seconds.
        #[serde(with = "crate::time::rational_ser")]
        duration: Seconds,
    },
    /// A transition, with both of its source sides (as stored on the model
    /// segment), so undo/redo restores it bit-for-bit.
    Transition {
        /// Segment id, stable across index shifts.
        id: u32,
        /// Blend length in exact seconds.
        #[serde(with = "crate::time::rational_ser")]
        dur: Seconds,
        /// Visual blend kind.
        kind: TransitionKind,
        /// The outgoing side, rendering the left neighbour.
        a: TransitionSource,
        /// The incoming side, rendering the right neighbour.
        b: TransitionSource,
    },
}

/// One undoable user action. A timeline edit carries the affected track's
/// before/after topology (verified by segment id/frame counts); a pool edit
/// carries the media list before/after. The enum keeps undo/redo exhaustive:
/// a new change kind is a compile error until it is handled.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Change {
    /// One track's segment topology changed.
    Track(TrackChange),
    /// The track set changed (add/mute/remove).
    Tracks(TracksChange),
    /// The media pool changed.
    Assets(AssetChange),
    /// A batch of changes undone as one step.
    Group(GroupChange),
    /// The media-group list changed.
    MediaGroups(MediaGroupsChange),
    /// A sequence's annotations changed.
    Annotations(AnnotationsChange),
    /// A sequence's audio-post settings changed.
    Audio(AudioChange),
}

impl Change {
    /// Human description of the change.
    pub fn desc(&self) -> &str {
        match self {
            Change::Track(c) => &c.desc,
            Change::Tracks(c) => &c.desc,
            Change::Assets(c) => &c.desc,
            Change::Group(c) => &c.desc,
            Change::MediaGroups(c) => &c.desc,
            Change::Annotations(c) => &c.desc,
            Change::Audio(c) => &c.desc,
        }
    }

    /// Playhead frame recorded with the change.
    pub fn playhead(&self) -> i64 {
        match self {
            Change::Track(c) => c.playhead,
            Change::Tracks(c) => c.playhead,
            Change::Assets(c) => c.playhead,
            Change::Group(c) => c.playhead,
            Change::MediaGroups(c) => c.playhead,
            Change::Annotations(c) => c.playhead,
            Change::Audio(c) => c.playhead,
        }
    }

    /// Provenance recorded with the change.
    pub fn provenance(&self) -> &Provenance {
        match self {
            Change::Track(c) => &c.provenance,
            Change::Tracks(c) => &c.provenance,
            Change::Assets(c) => &c.provenance,
            Change::Group(c) => &c.provenance,
            Change::MediaGroups(c) => &c.provenance,
            Change::Annotations(c) => &c.provenance,
            Change::Audio(c) => &c.provenance,
        }
    }
}

/// A timeline edit: the affected track's segments before and after, in
/// frames. Undo substitutes `before` for `after`; redo does the reverse.
/// `start_frame` is reserved (whole-track snapshots start at 0) for future
/// region-scoped entries. `playhead` is the timeline frame the edit was made
/// from, restored on undo/redo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackChange {
    /// Sequence the track belongs to.
    pub sequence: u32,
    /// 0-based index of the track.
    pub track: usize,
    /// First timeline frame covered by the snapshot (reserved; whole tracks
    /// start at 0).
    pub start_frame: i64,
    /// The track's segments before the edit.
    pub before: Vec<Atom>,
    /// The track's segments after the edit.
    pub after: Vec<Atom>,
    /// Timeline annotations before/after the edit, scoped to `sequence`.
    pub annotations_before: Vec<Annotation>,
    /// Timeline annotations after the edit.
    pub annotations_after: Vec<Annotation>,
    /// Human description of the change.
    pub desc: String,
    /// Timeline frame the edit was made from; restored on undo/redo.
    pub playhead: i64,
    /// Who recorded the change and when.
    pub provenance: Provenance,
}

/// A whole-track-list edit — adding, muting, or removing a track. Segment
/// edits carry a `TrackChange` (one track's topology); this is for the
/// operations that change the track *set*, which segment snapshots can't
/// express.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TracksChange {
    /// Sequence whose track list changed.
    pub sequence: u32,
    /// The track list before the edit.
    pub before: Vec<Track>,
    /// The track list after the edit.
    pub after: Vec<Track>,
    /// Timeline annotations before/after the edit, scoped to `sequence`.
    pub annotations_before: Vec<Annotation>,
    /// Timeline annotations after the edit.
    pub annotations_after: Vec<Annotation>,
    /// Human description of the change.
    pub desc: String,
    /// Timeline frame the edit was made from; restored on undo/redo.
    pub playhead: i64,
    /// Who recorded the change and when.
    pub provenance: Provenance,
}

/// A media-pool edit: the whole pool before and after (probes included).
/// Undo verifies the pool matches the recorded side, so an out-of-band change
/// refuses loudly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssetChange {
    /// The pool before the edit.
    pub before: Vec<Asset>,
    /// The pool after the edit.
    pub after: Vec<Asset>,
    /// Human description of the change.
    pub desc: String,
    /// Timeline frame the edit was made from; restored on undo/redo.
    pub playhead: i64,
    /// Who recorded the change and when.
    pub provenance: Provenance,
}

/// Several changes applied by one call, so one undo step restores the whole
/// batch. Undo runs the children in reverse, redo in order; each child still
/// verifies its own recorded side.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GroupChange {
    /// The grouped changes, applied in order.
    pub changes: Vec<Change>,
    /// Human description of the change.
    pub desc: String,
    /// Timeline frame the edit was made from; restored on undo/redo.
    pub playhead: i64,
    /// Who recorded the change and when.
    pub provenance: Provenance,
}

/// A media-group list edit: creating or removing a logical recording.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaGroupsChange {
    /// The media-group list before the edit.
    pub before: Vec<MediaGroup>,
    /// The media-group list after the edit.
    pub after: Vec<MediaGroup>,
    /// Human description of the change.
    pub desc: String,
    /// Timeline frame the edit was made from; restored on undo/redo.
    pub playhead: i64,
    /// Who recorded the change and when.
    pub provenance: Provenance,
}

/// An annotation-list edit: adding, removing or resolving an annotation.
/// `before`/`after` hold only `sequence`'s annotations — history stacks are
/// per sequence, so a project-wide snapshot would invalidate another stack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnnotationsChange {
    /// Sequence whose annotations changed.
    pub sequence: u32,
    /// The sequence's annotations before the edit.
    pub before: Vec<Annotation>,
    /// The sequence's annotations after the edit.
    pub after: Vec<Annotation>,
    /// Human description of the change.
    pub desc: String,
    /// Timeline frame the edit was made from; restored on undo/redo.
    pub playhead: i64,
    /// Who recorded the change and when.
    pub provenance: Provenance,
}

/// A sequence-level settings edit (audio post). Exact equality is the
/// verification, like the track list: a settings change outside the undo
/// stack refuses loudly rather than overwriting it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioChange {
    /// Sequence whose audio settings changed.
    pub sequence: u32,
    /// Settings before the edit.
    pub before: AudioSettings,
    /// Settings after the edit.
    pub after: AudioSettings,
    /// Human description of the change.
    pub desc: String,
    /// Timeline frame the edit was made from; restored on undo/redo.
    pub playhead: i64,
    /// Who recorded the change and when.
    pub provenance: Provenance,
}

fn scoped_annotations(project: &Project, sequence: u32) -> Vec<Annotation> {
    project.annotations_for(sequence).cloned().collect()
}

fn has_timeline_anchors(annotations: &[Annotation]) -> bool {
    annotations
        .iter()
        .any(|annotation| matches!(annotation.anchor, Anchor::Timeline { .. }))
}

/// Refuse to record an annotation edit on a stack it does not belong to.
fn check_annotation_sequence(project: &Project, sequence: u32, id: u32) -> Result<(), EditError> {
    match project.annotation(id) {
        Some(annotation) if annotation.sequence != sequence => {
            Err(EditError::AnnotationSequence(id, annotation.sequence))
        }
        _ => Ok(()),
    }
}

/// What an undo/redo restored: the description and the playhead frame.
#[derive(Debug, Clone, PartialEq)]
pub struct UndoOutcome {
    /// Human description of the change.
    pub desc: String,
    /// Timeline frame the edit was made from; restored on undo/redo.
    pub playhead: i64,
    /// Who recorded the change and when.
    pub provenance: Provenance,
}

fn atom_from_segment(seg: &Segment) -> Atom {
    match seg {
        Segment::Clip(c) => Atom::Clip {
            id: c.id,
            asset: c.asset,
            asset_in: c.asset_in,
            asset_out: c.asset_out,
            speed: c.speed,
            effects: c.effects.clone(),
        },
        Segment::Gap(g) => Atom::Gap {
            duration: g.duration,
        },
        Segment::Transition(t) => Atom::Transition {
            id: t.id,
            dur: t.dur,
            kind: t.kind,
            a: t.a.clone(),
            b: t.b.clone(),
        },
    }
}

fn segment_from_atom(atom: &Atom) -> Segment {
    match atom {
        Atom::Clip {
            id,
            asset,
            asset_in,
            asset_out,
            speed,
            effects,
        } => Segment::Clip(Clip {
            id: *id,
            asset: *asset,
            asset_in: *asset_in,
            asset_out: *asset_out,
            speed: *speed,
            effects: effects.clone(),
        }),
        Atom::Gap { duration } => Segment::Gap(Gap {
            duration: *duration,
        }),
        Atom::Transition {
            id,
            dur,
            kind,
            a,
            b,
        } => Segment::Transition(Transition {
            id: *id,
            dur: *dur,
            kind: *kind,
            a: a.clone(),
            b: b.clone(),
        }),
    }
}

fn snapshot_track(track: &Track) -> Vec<Atom> {
    track.segments.iter().map(atom_from_segment).collect()
}

/// The distinct tracks a batch touches, in first-seen order.
fn batch_tracks(batch: &Batch) -> Vec<usize> {
    let mut tracks = Vec::new();
    for op in &batch.ops {
        let track = match op {
            EditOp::Insert { track, .. }
            | EditOp::Remove { track, .. }
            | EditOp::Replace { track, .. } => *track,
        };
        if !tracks.contains(&track) {
            tracks.push(track);
        }
    }
    tracks
}

/// Which track a single-track batch touches.
fn batch_track(batch: &Batch, project: &Project) -> Result<usize, EditError> {
    match batch.ops.first() {
        Some(EditOp::Insert { track, .. })
        | Some(EditOp::Remove { track, .. })
        | Some(EditOp::Replace { track, .. }) => Ok(*track),
        None => video_track_index(project),
    }
}

/// Verify the live project still matches one side of `change` and substitute
/// the other. `forward == false` is undo (expect `after`, write `before`);
/// `true` is redo. Revalidates afterwards so a stale/foreign entry refuses
/// rather than corrupting the project.
fn substitute(project: &mut Project, change: &Change, forward: bool) -> Result<(), EditError> {
    match change {
        Change::Track(c) => substitute_topology(project, c, forward)?,
        Change::Tracks(c) => substitute_tracks(project, c, forward)?,
        Change::Assets(c) => substitute_assets(project, c, forward)?,
        Change::MediaGroups(c) => substitute_groups(project, c, forward)?,
        Change::Annotations(c) => substitute_annotations(project, c, forward)?,
        Change::Audio(c) => substitute_audio(project, c, forward)?,
        Change::Group(c) => {
            if forward {
                for change in &c.changes {
                    substitute(project, change, true)?;
                }
            } else {
                for change in c.changes.iter().rev() {
                    substitute(project, change, false)?;
                }
            }
        }
    }
    project.validate().map_err(EditError::from)
}

fn substitute_tracks(
    project: &mut Project,
    change: &TracksChange,
    forward: bool,
) -> Result<(), EditError> {
    let (expected, write) = if forward {
        (&change.before, &change.after)
    } else {
        (&change.after, &change.before)
    };
    let (expected_annotations, write_annotations) = if forward {
        (&change.annotations_before, &change.annotations_after)
    } else {
        (&change.annotations_after, &change.annotations_before)
    };
    let live_annotations: Vec<Annotation> =
        project.annotations_for(change.sequence).cloned().collect();
    if project.timeline.tracks != *expected || live_annotations != *expected_annotations {
        return Err(EditError::History(
            "track list changed outside the undo stack".to_string(),
        ));
    }
    project.timeline.tracks = write.clone();
    project.replace_annotations(change.sequence, write_annotations.clone());
    Ok(())
}

/// Verify the live track matches one side of `change` (by segment id and
/// frame counts) and substitute the other.
fn substitute_topology(
    project: &mut Project,
    change: &TrackChange,
    forward: bool,
) -> Result<(), EditError> {
    let (expected, write) = if forward {
        (&change.before, &change.after)
    } else {
        (&change.after, &change.before)
    };
    let (expected_annotations, write_annotations) = if forward {
        (&change.annotations_before, &change.annotations_after)
    } else {
        (&change.annotations_after, &change.annotations_before)
    };
    let live_annotations: Vec<Annotation> =
        project.annotations_for(change.sequence).cloned().collect();
    let track = project
        .timeline
        .tracks
        .get_mut(change.track)
        .ok_or(EditError::TrackNotFound(change.track))?;
    let live = snapshot_track(track);
    if live != *expected || live_annotations != *expected_annotations {
        return Err(EditError::History(
            "timeline changed outside the undo stack".to_string(),
        ));
    }
    track.segments = write.iter().map(segment_from_atom).collect();
    project.replace_annotations(change.sequence, write_annotations.clone());
    Ok(())
}

/// Verify the live sequence's audio settings match one side of `change`
/// (exact equality) and substitute the other.
fn substitute_audio(
    project: &mut Project,
    change: &AudioChange,
    forward: bool,
) -> Result<(), EditError> {
    let (expected, write) = if forward {
        (&change.before, &change.after)
    } else {
        (&change.after, &change.before)
    };
    let sequence = project
        .sequence_mut(change.sequence)
        .ok_or_else(|| EditError::History(format!("sequence #{} is missing", change.sequence)))?;
    if sequence.audio != *expected {
        return Err(EditError::History(
            "sequence audio changed outside the undo stack".to_string(),
        ));
    }
    sequence.audio = *write;
    Ok(())
}

/// Verify the live group list matches one side of `change` (exact equality)
/// and substitute the other.
fn substitute_groups(
    project: &mut Project,
    change: &MediaGroupsChange,
    forward: bool,
) -> Result<(), EditError> {
    let (expected, write) = if forward {
        (&change.before, &change.after)
    } else {
        (&change.after, &change.before)
    };
    if project.groups != *expected {
        return Err(EditError::History(
            "media groups changed outside the undo stack".to_string(),
        ));
    }
    project.groups = write.clone();
    Ok(())
}

/// Verify the live annotations for `change.sequence` match one side of the
/// change, then substitute only that sequence's list.
fn substitute_annotations(
    project: &mut Project,
    change: &AnnotationsChange,
    forward: bool,
) -> Result<(), EditError> {
    let (expected, write) = if forward {
        (&change.before, &change.after)
    } else {
        (&change.after, &change.before)
    };
    let live: Vec<Annotation> = project.annotations_for(change.sequence).cloned().collect();
    if live != *expected {
        return Err(EditError::History(
            "annotations changed outside the undo stack".to_string(),
        ));
    }
    project.replace_annotations(change.sequence, write.clone());
    Ok(())
}

/// Verify the live media pool matches one side of `change` (exact equality,
/// including probes) and substitute the other.
fn substitute_assets(
    project: &mut Project,
    change: &AssetChange,
    forward: bool,
) -> Result<(), EditError> {
    let (expected, write) = if forward {
        (&change.before, &change.after)
    } else {
        (&change.after, &change.before)
    };
    if project.media != *expected {
        return Err(EditError::History(
            "media pool changed outside the undo stack".to_string(),
        ));
    }
    project.media = write.clone();
    Ok(())
}

/// Apply ops in order; on any failure, roll back the applied prefix in
/// reverse so the project is exactly as it was before.
fn apply_batch(project: &mut Project, ops: &[EditOp]) -> Result<(), EditError> {
    for (applied, op) in ops.iter().enumerate() {
        if let Err(e) = op.apply(project) {
            for prev in ops[..applied].iter().rev() {
                // Inverses of applied ops must succeed; if they don't,
                // that's a bug we want to see loudly, not silently corrupt.
                prev.invert().apply(project).expect("history rollback");
            }
            return Err(e);
        }
    }
    Ok(())
}
