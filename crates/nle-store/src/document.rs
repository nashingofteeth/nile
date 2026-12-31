//! Persisting the project and its undo sidecar, and re-baselining history
//! after a whole-project rebuild.

use std::path::Path;

use nle_core::document::Document;
use nle_core::edit::{self, Histories};
use nle_core::project::ProjectError;

use crate::history::HistoriesStore;
use crate::project::ProjectStore;

/// Save a [`Document`] and its history sidecar.
pub trait DocumentStore {
    /// Clamp, validate, then save. The only persisted write path: a model that
    /// would not load again (including a group over an unpooled asset) must not
    /// reach disk.
    fn save(&mut self, path: &Path) -> Result<(), ProjectError>;

    /// Persist the undo stack beside the project file at `project_path`
    /// (writing `.nile/project-<name>/history.json`, never the project file).
    fn save_history(&self, project_path: &Path) -> std::io::Result<()>;

    /// Drop every stack and remove the sidecar (a rebuild re-baselines). A
    /// sidecar removal failure leaves the stacks untouched and returns the
    /// error, so callers cannot pair a rebuilt project with an old stack.
    fn reset_history(&mut self, project_path: &Path) -> std::io::Result<()>;
}

impl DocumentStore for Document {
    fn save(&mut self, path: &Path) -> Result<(), ProjectError> {
        // Repair a copy: clamping (including each sequence's stored playhead,
        // session state a front-end may have left outside `[0, last_frame]`)
        // and the revision bump are writes. A model `validate` refuses must
        // leave the in-memory document exactly as it was; only a persist that
        // succeeded adopts the repaired copy.
        let mut project = self.project().clone();
        let mut histories = self.histories().clone();
        if !edit::clamp_project_all(&mut project).is_empty() {
            project.bump_revision();
        }
        // The saved project is canonical: bring recorded undo/redo snapshots
        // across every sequence onto the same grid/media, so undo restores a
        // state the next save leaves alone and redo keeps matching.
        histories.clamp_snapshots(&project);
        project.validate()?;
        project.invariants()?;
        project.save(path)?;
        *self = Document::with_histories(project, histories);
        Ok(())
    }

    fn save_history(&self, project_path: &Path) -> std::io::Result<()> {
        self.histories()
            .save(&<Histories as HistoriesStore>::sidecar_path(project_path))
    }

    fn reset_history(&mut self, project_path: &Path) -> std::io::Result<()> {
        <Histories as HistoriesStore>::remove_sidecar(project_path)?;
        let mut histories = Histories::default();
        histories.ensure(self.project().active_id());
        self.set_histories(histories);
        Ok(())
    }
}
