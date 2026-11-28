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
use std::path::Path;

use crate::action::Outcome;
use crate::edit::{self, Actor, Histories, History};
use crate::project::{Project, ProjectDiff, ProjectError, VideoSettings};
use crate::time::Seconds;

mod actions;
mod assets;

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
        let id = self.project.add_sequence(name, fps, video)?;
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
        if fps.is_some_and(|fps| fps <= Seconds::from_integer(0)) {
            return Err(ProjectError::NonPositiveFps(
                self.project.next_sequence_id()?,
            ));
        }
        let id = self.project.derive_sequence(from, name, fps, video)?;
        self.histories.ensure(id);
        self.project.bump_revision();
        Ok(id)
    }

    /// Consume the document, returning the project and every stack.
    pub fn into_parts(self) -> (Project, Histories) {
        (self.project, self.histories)
    }

    /// Move the stored playhead to `at`, clamped to the timeline; returns
    /// where it landed.
    pub fn set_playhead(&mut self, at: f64) -> f64 {
        self.project.set_playhead(at)
    }

    /// Fill the sequence settings from the first clip (a real NLE sets the
    /// project's rate and size once, from the clip that defines it). Filling
    /// a setting is a model write, so it bumps the revision; an already-filled
    /// sequence (the normal repeat call) does not.
    pub fn set_sequence(&mut self, fps: Option<Seconds>, video: Option<VideoSettings>) {
        let fps_set = self.project.fps.is_none() && fps.is_some();
        let video_set = self.project.video.is_none() && video.is_some();
        if fps_set {
            self.project.fps = fps;
        }
        if video_set {
            self.project.video = video;
        }
        if fps_set || video_set {
            self.project.bump_revision();
        }
    }

    /// Clamp, validate, then save. The only persisted write path: a model that
    /// would not load again (including a group over an unpooled asset) must not
    /// reach disk. A clamp that actually repaired the model is a model write,
    /// so it bumps the revision; a clean save — the normal case, and every
    /// playhead-only one — leaves it alone.
    pub fn save(&mut self, path: &Path) -> Result<(), ProjectError> {
        // Repair a copy: clamping (including each sequence's stored playhead,
        // session state a front-end may have left outside `[0, last_frame]`)
        // and the revision bump are writes. A model `validate` refuses must
        // leave the in-memory document exactly as it was; only a persist that
        // succeeded adopts the repaired copy.
        let mut project = self.project.clone();
        if !edit::clamp_project_all(&mut project).is_empty() {
            project.bump_revision();
        }
        project.validate()?;
        project.save(path)?;
        self.project = project;
        Ok(())
    }

    /// Persist the undo stack beside the project.
    pub fn save_history(&self, path: &Path) -> std::io::Result<()> {
        self.histories.save(path)
    }

    /// Drop every stack and remove the sidecar (a rebuild re-baselines).
    pub fn reset_history(&mut self, project_path: &Path) {
        self.histories = Histories::default();
        self.histories.ensure(self.project.active_id());
        Histories::remove_sidecar(project_path);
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
