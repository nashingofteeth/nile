//! The project and its undo stacks, owned together.
//!
//! They are only meaningful as a pair: undo verifies the exact topology the
//! change was recorded from, so a project swapped without its history (or a
//! history carried across a reload) fails at runtime with "history entry does
//! not apply". Owning both makes that drift unrepresentable.
//!
//! Each sequence keeps its own stack. Switching sequences switches undo, so
//! a change recorded against one timeline can never replay against another.
//!
//! It is also the only type that saves a project, and `save` clamps to the
//! media first — so no front-end can persist a clip that reads past EOF, even
//! a new command that never heard of `clamp_project`. Construction is still a
//! plain [`Project`] (imports build one from an EDL/OTIO/detection); adoption
//! goes through [`Document::new`] or [`Document::rebuild`].

use std::ops::Deref;

use crate::action::Outcome;
use crate::edit::{self, Actor, Histories, History};
use crate::intent::EvidenceBundle;
use crate::jobs::ExportPreset;
use crate::project::{Fit, Project, ProjectDiff, ProjectError, VideoSettings, check_sequence_fps};
use crate::time::Seconds;

mod actions;
mod assets;
mod intent;

/// A project plus one undo stack per sequence. Undo acts on the active
/// sequence only, so a switch can never replay a change recorded against a
/// different timeline.
#[derive(Debug)]
pub struct Document {
    project: Project,
    histories: Histories,
}

/// What a batch produced: the normal action outcome plus any clamp notes
/// collected while applying it. Warnings are session-only and preview-only.
#[derive(Debug, Clone, PartialEq)]
pub struct BatchOutcome {
    /// What the action reported.
    pub outcome: Outcome,
    /// Clamp repairs the apply had to make, for the message line.
    pub warnings: Vec<String>,
}

/// What a preview produced: the hypothetical outcome, a structural diff and
/// the clamp warnings the real apply would have to repair. Nothing is saved.
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewOutcome {
    /// The outcome the real apply would report.
    pub outcome: Outcome,
    /// Structural before/after diff, for the preview.
    pub diff: ProjectDiff,
    /// Clamp warnings the real apply would have to repair.
    pub warnings: Vec<String>,
    /// Intent preview evidence bundle; absent for action previews.
    pub evidence: Option<EvidenceBundle>,
}

impl Default for Document {
    fn default() -> Self {
        Self::new(Project::new())
    }
}

impl Document {
    /// Adopt a project as-is, with an empty stack (load, tests).
    pub fn new(project: Project) -> Self {
        let mut histories = Histories::default();
        histories.ensure(project.active_id());
        Self { project, histories }
    }

    /// Adopt a project and the stack persisted beside it (a TUI/CLI reload).
    pub fn with_history(project: Project, history: History) -> Self {
        let mut histories = Histories::from_history(project.active_id(), history);
        histories.set_actor(Actor::Human);
        Self { project, histories }
    }

    /// Adopt a project and every sequence's stack (the sidecar load).
    pub fn with_histories(project: Project, histories: Histories) -> Self {
        let mut histories = histories;
        histories.ensure(project.active_id());
        Self { project, histories }
    }

    /// Adopt a freshly built project — init, import, detect — clamped to its
    /// media, with a fresh stack. Returns the clamp notes for the caller to
    /// print; the project is already corrected either way.
    pub fn rebuild(project: Project) -> (Self, Vec<String>) {
        let mut doc = Self::new(project);
        let notes = edit::clamp_project_all(&mut doc.project);
        doc.project.bump_revision();
        (doc, notes)
    }

    /// The monotonic model revision. Compare-and-swap clients use it as the
    /// `base_revision`; playhead-only saves leave it unchanged.
    pub fn revision(&self) -> u64 {
        self.project.revision
    }

    /// Replace the active sequence's stack (`Histories::load` in tests, the
    /// TUI's scratch dump). Other sequences keep theirs.
    pub fn set_history(&mut self, history: History) {
        self.histories.set(self.project.active_id(), history);
    }

    /// Replace every sequence's stack (loading the sidecar).
    pub fn set_histories(&mut self, histories: Histories) {
        self.histories = histories;
        self.histories.ensure(self.project.active_id());
    }

    /// Set the actor recorded on subsequent history entries. The TUI and
    /// one-shot CLI leave the default (`Human`); the protocol sets an agent.
    pub fn set_actor(&mut self, actor: Actor) {
        self.histories.set_actor(actor);
    }

    /// The actor new history entries are recorded under.
    pub fn actor(&self) -> &Actor {
        self.histories.actor()
    }

    /// The underlying project.
    pub fn project(&self) -> &Project {
        &self.project
    }

    /// The active sequence's undo stack.
    pub fn history(&self) -> &History {
        self.histories
            .get(self.project.active_id())
            .expect("active sequence has a history")
    }

    /// Every sequence's undo stack.
    pub fn histories(&self) -> &Histories {
        &self.histories
    }

    /// Make `id` the active sequence and switch undo to its stack.
    pub fn select_sequence(&mut self, id: u32) -> Result<(), ProjectError> {
        self.project.select_sequence(id)?;
        self.histories.ensure(id);
        Ok(())
    }

    /// Add an empty sequence (not active) and bump the model revision. A new
    /// sequence is a whole-project change, but it is not undoable.
    pub fn add_sequence(
        &mut self,
        name: impl Into<String>,
        fps: Option<Seconds>,
        video: Option<VideoSettings>,
    ) -> Result<u32, ProjectError> {
        self.add_sequence_with_preset(name, fps, video, None)
    }

    /// Add an empty sequence with an explicit default export tier (not active).
    pub fn add_sequence_with_preset(
        &mut self,
        name: impl Into<String>,
        fps: Option<Seconds>,
        video: Option<VideoSettings>,
        preset: Option<ExportPreset>,
    ) -> Result<u32, ProjectError> {
        self.add_sequence_with_fit(name, fps, video, preset, None)
    }

    /// Add an empty sequence with an explicit default export tier and fit.
    pub fn add_sequence_with_fit(
        &mut self,
        name: impl Into<String>,
        fps: Option<Seconds>,
        video: Option<VideoSettings>,
        preset: Option<ExportPreset>,
        fit: Option<Fit>,
    ) -> Result<u32, ProjectError> {
        if fps.is_some_and(|fps| fps <= Seconds::from_integer(0)) {
            return Err(ProjectError::NonPositiveFps(
                self.project.next_sequence_id()?,
            ));
        }
        if video
            .as_ref()
            .is_some_and(|video| video.width == 0 || video.height == 0)
        {
            return Err(ProjectError::ZeroCanvas(self.project.next_sequence_id()?));
        }
        let id = self
            .project
            .add_sequence_with_fit(name, fps, video, preset, fit)?;
        self.histories.ensure(id);
        self.project.bump_revision();
        Ok(id)
    }

    /// Copy a sequence snapshot into a new sequence (not active).
    ///
    /// The source and copy share the media pool but not timelines or undo
    /// stacks; the copy is not undoable, like `add_sequence`. `fps`/`video`
    /// override the source settings when present; expectations are copied,
    /// notes/markers stay on the source.
    pub fn derive_sequence(
        &mut self,
        from: u32,
        name: impl Into<String>,
        fps: Option<Seconds>,
        video: Option<VideoSettings>,
    ) -> Result<u32, ProjectError> {
        self.derive_sequence_with_preset(from, name, fps, video, None)
    }

    /// Copy a sequence snapshot, overriding the copied default export tier
    /// when `preset` is present (not active).
    pub fn derive_sequence_with_preset(
        &mut self,
        from: u32,
        name: impl Into<String>,
        fps: Option<Seconds>,
        video: Option<VideoSettings>,
        preset: Option<ExportPreset>,
    ) -> Result<u32, ProjectError> {
        self.derive_sequence_with_fit(from, name, fps, video, preset, None)
    }

    /// Copy a sequence snapshot, overriding the copied default export tier
    /// and fit when present (not active).
    pub fn derive_sequence_with_fit(
        &mut self,
        from: u32,
        name: impl Into<String>,
        fps: Option<Seconds>,
        video: Option<VideoSettings>,
        preset: Option<ExportPreset>,
        fit: Option<Fit>,
    ) -> Result<u32, ProjectError> {
        if fps.is_some_and(|fps| fps <= Seconds::from_integer(0)) {
            return Err(ProjectError::NonPositiveFps(
                self.project.next_sequence_id()?,
            ));
        }
        let id = self
            .project
            .derive_sequence_with_fit(from, name, fps, video, preset, fit)?;
        self.histories.ensure(id);
        self.project.bump_revision();
        Ok(id)
    }

    /// Regenerate a derived sequence from its current source. Like
    /// [`derive_sequence`](Self::derive_sequence) this is a whole-sequence
    /// model write: it bumps the revision and is not undoable. The target's
    /// history stack is replaced with an empty one (the old entries name a
    /// timeline that no longer exists), so `force` cannot leave a usable undo
    /// step behind. A refusal leaves the project and every stack untouched.
    pub fn regenerate_sequence(&mut self, id: u32, force: bool) -> Result<String, ProjectError> {
        self.regenerate_sequence_with_preset(id, force, None)
    }

    /// Like [`regenerate_sequence`](Self::regenerate_sequence), with a
    /// one-time pin/inherit choice applied while the target is rebuilt. The
    /// history reset and revision bump are the same for every choice.
    pub fn regenerate_sequence_with_preset(
        &mut self,
        id: u32,
        force: bool,
        preset: Option<crate::PresetChoice>,
    ) -> Result<String, ProjectError> {
        let desc = self
            .project
            .regenerate_sequence_with_preset(id, force, preset)?;
        self.histories.reset(id);
        self.project.bump_revision();
        Ok(desc)
    }

    /// Rename a sequence. A metadata write: revision bump, no `manual_edits`
    /// (a rename does not invalidate a derived timeline) and no undo entry; a
    /// same-name rename changes nothing.
    pub fn rename_sequence(
        &mut self,
        id: u32,
        name: impl Into<String>,
    ) -> Result<String, ProjectError> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(ProjectError::EmptySequenceName);
        }
        let current = self
            .project
            .sequence(id)
            .ok_or(ProjectError::SequenceNotFound(id))?
            .name
            .clone();
        if current == name {
            return Ok(format!("sequence #{id} is already named {name:?}"));
        }
        self.project
            .sequence_mut(id)
            .expect("just looked up the sequence")
            .name = name.clone();
        self.project.bump_revision();
        Ok(format!(
            "sequence #{id} renamed from {current:?} to {name:?}"
        ))
    }

    /// Remove a sequence, its annotations and its undo stack. A whole-project
    /// write: the last sequence is refused, the active id moves to the first
    /// survivor, and the revision bumps. Not undoable.
    pub fn remove_sequence(&mut self, id: u32) -> Result<String, ProjectError> {
        let name = self
            .project
            .sequence(id)
            .ok_or(ProjectError::SequenceNotFound(id))?
            .name
            .clone();
        if self.project.sequences.len() <= 1 {
            return Err(ProjectError::NoSequences);
        }
        let used_by: Vec<u32> = self
            .project
            .sequences
            .iter()
            .filter(|sequence| sequence.id != id)
            .flat_map(|sequence| sequence.timeline.tracks.iter())
            .flat_map(|track| track.segments.iter())
            .filter_map(|segment| match segment {
                crate::timeline::Segment::Sequence(nested) if nested.sequence == id => {
                    Some(nested.id)
                }
                _ => None,
            })
            .collect();
        if !used_by.is_empty() {
            return Err(ProjectError::SequenceInUse(id, used_by));
        }
        self.project.sequences.retain(|sequence| sequence.id != id);
        self.project
            .annotations
            .retain(|annotation| annotation.sequence != id);
        self.histories.remove(id);
        if self.project.active_id() == id {
            let next = self.project.sequences[0].id;
            self.select_sequence(next)?;
        }
        self.project.bump_revision();
        Ok(format!("sequence #{id} {name} removed"))
    }

    /// Set a sequence's fit. A settings write like `set_export_preset`
    /// (revision bump, `manual_edits`, no undo entry). A same-value set on a
    /// derived sequence still pins its regenerate spec fit, but does not bump
    /// the revision or manual-edit count.
    pub fn set_fit(&mut self, id: u32, fit: Fit) -> Result<String, ProjectError> {
        let name = self
            .project
            .sequence(id)
            .ok_or(ProjectError::SequenceNotFound(id))?
            .name
            .clone();
        if self.project.set_fit(id, fit)? {
            self.project.bump_manual_edits_on(id);
            self.project.bump_revision();
        }
        Ok(format!("sequence #{id} {name} fit {}", fit.label()))
    }

    /// Set where a sequence's sound comes from. A settings write like
    /// `set_export_preset` (revision bump, `manual_edits`, no undo entry). A
    /// same-value set on a derived sequence still pins its regenerate spec,
    /// but does not bump the revision or manual-edit count.
    pub fn set_audio_source(
        &mut self,
        id: u32,
        source: crate::AudioSource,
    ) -> Result<String, ProjectError> {
        let name = self
            .project
            .sequence(id)
            .ok_or(ProjectError::SequenceNotFound(id))?
            .name
            .clone();
        if self.project.set_audio_source(id, source)? {
            self.project.bump_manual_edits_on(id);
            self.project.bump_revision();
        }
        Ok(format!(
            "sequence #{id} {name} audio source {}",
            source.label()
        ))
    }

    /// Set a sequence's default export tier. A settings write like
    /// `add_sequence` (revision bump, `manual_edits`, no undo entry); a no-op
    /// changes nothing. A derived sequence also records the tier in its
    /// origin spec, so a regeneration keeps the user's choice.
    pub fn set_export_preset(
        &mut self,
        id: u32,
        preset: ExportPreset,
    ) -> Result<String, ProjectError> {
        let name = self
            .project
            .sequence(id)
            .ok_or(ProjectError::SequenceNotFound(id))?
            .name
            .clone();
        if self.project.set_export_preset(id, preset)? {
            self.project.bump_manual_edits_on(id);
            self.project.bump_revision();
        }
        Ok(format!(
            "sequence #{id} {name} export preset {}",
            preset.label()
        ))
    }

    /// Drop a derived sequence's pinned export tier and follow its source
    /// again. A settings write like [`set_export_preset`](Self::set_export_preset):
    /// revision bump, `manual_edits`, no undo entry; a repeat is a no-op.
    pub fn inherit_export_preset(&mut self, id: u32) -> Result<String, ProjectError> {
        let name = self
            .project
            .sequence(id)
            .ok_or(ProjectError::SequenceNotFound(id))?
            .name
            .clone();
        let changed = self.project.inherit_export_preset(id)?;
        let tier = self
            .project
            .sequence(id)
            .expect("the sequence was just configured")
            .export_preset;
        if changed {
            self.project.bump_manual_edits_on(id);
            self.project.bump_revision();
        }
        Ok(format!(
            "sequence #{id} {name} export preset inherited ({})",
            tier.label()
        ))
    }

    /// Consume the document, returning the project and every stack.
    pub fn into_parts(self) -> (Project, Histories) {
        (self.project, self.histories)
    }

    /// Check the model invariants on this document (also reachable through
    /// `Deref<Target = Project>`; this inherent method keeps the documented
    /// `Document::invariants()` spelling explicit).
    pub fn invariants(&self) -> Result<(), crate::project::InvariantError> {
        self.project.invariants()
    }

    /// Move the stored playhead to `at`, clamped to the timeline; returns
    /// where it landed.
    pub fn set_playhead(&mut self, at: f64) -> f64 {
        self.project.set_playhead(at)
    }

    /// Fill the sequence settings from the first clip (a real NLE sets the
    /// project's rate and size once, from the clip that defines it). Filling
    /// a setting is a model write, so it bumps the revision; an already-filled
    /// sequence (the normal repeat call) does not. A rate that fails
    /// `check_sequence_fps` is refused before any field changes.
    pub fn set_sequence(
        &mut self,
        fps: Option<Seconds>,
        video: Option<VideoSettings>,
    ) -> Result<(), ProjectError> {
        let mut fps_set = false;
        let video_set = self.project.video.is_none() && video.is_some();
        if let Some(fps) = fps
            && self.project.fps.is_none()
        {
            check_sequence_fps(self.project.active_id(), fps)?;
            fps_set = true;
            let old_fps = self.project.fps;
            self.project.fps = Some(fps);
            // Adopting a frame grid can snap existing clips/transitions/text
            // below the grid. Clamp now, while the write is visible, re-anchor
            // or drop annotations those clips held, and bring every recorded
            // history snapshot (tracks, annotations and playhead frames) onto
            // the same grid. If the clamp would drop recorded segments, the old
            // history no longer describes this timeline, so re-baseline it.
            let before_tracks = self.project.timeline.tracks.clone();
            let _ = crate::edit::clamp_project(&mut self.project);
            let _ = crate::edit::clamp_annotations(&mut self.project, &before_tracks);
            let active = self.project.active_id();
            let project = &self.project;
            let ok = self
                .histories
                .get_mut(active)
                .clamp_snapshots(project, old_fps);
            if !ok {
                self.histories.reset(active);
            }
        }
        if video_set {
            self.project.video = video;
        }
        if fps_set || video_set {
            self.project.bump_revision();
        }
        Ok(())
    }
}

#[cfg(any(test, feature = "testing"))]
impl Document {
    /// Mutable access to the underlying project for test fixtures.
    pub fn project_mut(&mut self) -> &mut Project {
        &mut self.project
    }
}

impl Deref for Document {
    type Target = Project;

    fn deref(&self) -> &Project {
        &self.project
    }
}

#[cfg(test)]
mod tests;
