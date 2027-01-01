//! Project file loading and atomic saving.
//!
//! The format is the EDL, JSON with exact rational times. There is no silent
//! migration: an unknown version is rejected, never misread. `nile project
//! migrate` is the explicit one-way rewrite for v25/v26/v28/v29/v30/v31/v32/v33/v34/v35/v36/v37
//! files to v38 (and backs up/resets a pre-v41 history sidecar).

use std::fs;
use std::io::Write as _;
use std::path::Path;

use nle_core::project::{PROJECT_VERSION, Project, ProjectError};
use tempfile::NamedTempFile;

/// Read and atomically persist a [`Project`] file.
pub trait ProjectStore: Sized {
    /// Read and validate a project file.
    ///
    /// A missing file is [`ProjectError::NotFound`]; a version other than
    /// `PROJECT_VERSION` is refused rather than migrated.
    fn load(path: &Path) -> Result<Self, ProjectError>;

    /// Validate and atomically save this project.
    fn save(&self, path: &Path) -> Result<(), ProjectError>;
}

/// Only the version, so a newer body's unknown fields/variants never reach
/// serde before the gate.
#[derive(serde::Deserialize)]
struct VersionProbe {
    version: u32,
}

impl ProjectStore for Project {
    fn load(path: &Path) -> Result<Self, ProjectError> {
        let text = match fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(ProjectError::NotFound(path.to_path_buf()));
            }
            Err(e) => return Err(e.into()),
        };
        // Read the version before the body: a newer file may add an enum
        // variant this build cannot parse, and the refusal must name the
        // version rather than report an unknown-variant schema error.
        let probe: VersionProbe = serde_json::from_str(&text)?;
        if probe.version != PROJECT_VERSION {
            return Err(ProjectError::Version(probe.version));
        }
        let project: Project = serde_json::from_str(&text)?;
        project.validate()?;
        project.check_source_bounds()?;
        project.invariants()?;
        Ok(project)
    }

    /// Atomic save: write a temp file in the same directory, then rename
    /// over the target. A crash mid-write can't corrupt the project.
    ///
    /// Validates first, so the writer itself guarantees a loadable file (a
    /// raw `Project::save` cannot be the one path around the load checks).
    /// A symlinked project is an alias, not a second project: resolve the link
    /// first so the rename updates the real file and the link survives (a
    /// rename over the link would replace the link with a regular file). The
    /// fallback keeps `init`'s not-yet-created path lexical.
    fn save(&self, path: &Path) -> Result<(), ProjectError> {
        if self.version() != PROJECT_VERSION {
            return Err(ProjectError::Version(self.version()));
        }
        self.validate()?;
        self.check_source_bounds()?;
        self.invariants()?;
        let real = std::fs::canonicalize(path).ok();
        let path = real.as_deref().unwrap_or(path);
        let mut json = serde_json::to_string_pretty(self)?;
        json.push('\n');
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        // A `NamedTempFile` is 0600, so a plain rename would silently narrow an
        // existing project's mode (a user's 0644 becomes 0600). Carry the
        // target's mode across the atomic replace; a brand-new file keeps the
        // temp's private 0600. On Windows `Permissions` has only the read-only
        // bit, so this copies that flag and nothing else.
        let existing = fs::metadata(path).ok().map(|m| m.permissions());
        let tmp = NamedTempFile::new_in(dir)?;
        tmp.as_file().write_all(json.as_bytes())?;
        if let Some(permissions) = existing {
            fs::set_permissions(tmp.path(), permissions)?;
        }
        tmp.persist(path).map_err(|e| e.error)?;
        Ok(())
    }
}
