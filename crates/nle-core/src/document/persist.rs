//! Persisting the project and its undo sidecar, and re-baselining history
//! after a whole-project rebuild.

use std::path::Path;

use super::Document;
use crate::edit::{self, Histories};
use crate::project::ProjectError;

impl Document {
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
        debug_assert!(
            project.invariants().is_ok(),
            "model invariants after save clamp: {:?}",
            project.invariants()
        );
        project.save(path)?;
        self.project = project;
        Ok(())
    }

    /// Persist the undo stack beside the project file at `project_path`
    /// (writing `.nile/project-<name>/history.json`, never the project file).
    pub fn save_history(&self, project_path: &Path) -> std::io::Result<()> {
        self.histories.save(&Histories::sidecar_path(project_path))
    }

    /// Drop every stack and remove the sidecar (a rebuild re-baselines).
    pub fn reset_history(&mut self, project_path: &Path) {
        self.histories = Histories::default();
        self.histories.ensure(self.project.active_id());
        Histories::remove_sidecar(project_path);
    }
}
