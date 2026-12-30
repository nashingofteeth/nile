//! Persisting the per-sequence undo/redo stacks beside the project.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use nle_core::edit::{HISTORY_VERSION, Histories, HistoriesState};

use crate::state;

/// Load, save and remove the history sidecar for a project.
pub trait HistoriesStore: Sized {
    /// Drop every stack and remove the sidecar (a rebuild re-baselines).
    fn remove_sidecar(project_path: &Path) -> std::io::Result<()>;

    /// Sidecar path for a project file (`nile.json` →
    /// `.nile/project-nile.json/history.json`).
    fn sidecar_path(project_path: &Path) -> PathBuf;

    /// Load a project's histories, copying an old adjacent sidecar into the
    /// state directory once if the new one does not exist yet.
    fn load_project(project_path: &Path) -> Result<Self, std::io::Error>;

    /// Load only the current sidecar, with no legacy copy-in.
    fn load_current_or_empty(project_path: &Path) -> Result<Self, std::io::Error>;

    /// Read the stack a write would see without migrating or writing.
    fn load_without_migration(project_path: &Path) -> Result<Self, std::io::Error>;

    /// Load a sidecar that may be written after the command succeeds.
    fn load_project_or_empty(project_path: &Path) -> Result<Self, std::io::Error>;

    /// Atomic save to the sidecar file (crash can't corrupt it).
    fn save(&self, path: &Path) -> std::io::Result<()>;

    /// Load a sidecar at an explicit path.
    fn load(path: &Path) -> Result<Self, std::io::Error>;
}

/// Only the version, so a pre-v28 sidecar (with no `stacks`) is refused by
/// version instead of failing as a missing field.
#[derive(serde::Deserialize)]
struct VersionProbe {
    version: u32,
}

fn old_layout_error(path: &Path) -> std::io::Error {
    std::io::Error::other(format!(
        "history at {} uses the old .nile/<stem>/ layout; run `nile project migrate` \
         to back it up and reset it",
        path.display()
    ))
}

impl HistoriesStore for Histories {
    fn remove_sidecar(project_path: &Path) -> std::io::Result<()> {
        // Read every existing sidecar before removing anything: an unreadable
        // file must abort the reset (leaving it in place for a later retry)
        // rather than be unlinked and lost. Current sidecar is removed last:
        // if a legacy path refuses removal, the stack this build reads is
        // still intact, and earlier removals roll back with private 0600
        // restored files. Any restore failure is reported with the removal
        // error instead of being silently discarded.
        let paths = [
            state::legacy_stem_history_path(project_path),
            state::legacy_history_path(project_path),
            Self::sidecar_path(project_path),
        ];
        let mut snapshots: Vec<(PathBuf, Vec<u8>)> = Vec::new();
        for path in &paths {
            match state::snapshot_file(path) {
                Ok(Some(bytes)) => snapshots.push((path.clone(), bytes)),
                Ok(None) => {}
                Err(error) => {
                    return Err(std::io::Error::new(
                        error.kind(),
                        format!("read history sidecar {}: {error}", path.display()),
                    ));
                }
            }
        }
        let mut removed: Vec<PathBuf> = Vec::new();
        for path in paths {
            match std::fs::remove_file(&path) {
                Ok(()) => removed.push(path),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    let mut restore_error = None;
                    for (snapshot_path, bytes) in &snapshots {
                        if removed.contains(snapshot_path)
                            && let Err(restore) = state::restore_private_file(snapshot_path, bytes)
                            && restore_error.is_none()
                        {
                            restore_error = Some(std::io::Error::new(
                                restore.kind(),
                                format!("{}: {restore}", snapshot_path.display()),
                            ));
                        }
                    }
                    return Err(match restore_error {
                        Some(restore) => std::io::Error::new(
                            error.kind(),
                            format!("{error}; restoring history sidecar failed: {restore}"),
                        ),
                        None => error,
                    });
                }
            }
        }
        Ok(())
    }

    fn sidecar_path(project_path: &Path) -> PathBuf {
        state::history_path(project_path)
    }

    fn load_project(project_path: &Path) -> Result<Self, std::io::Error> {
        let path = Self::sidecar_path(project_path);
        match Self::load(&path) {
            Ok(histories) => Ok(histories),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let legacy = state::legacy_history_path(project_path);
                let old_stem = state::legacy_stem_history_path(project_path);
                if old_stem.exists() {
                    return Err(old_layout_error(&old_stem));
                }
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

    fn load_current_or_empty(project_path: &Path) -> Result<Self, std::io::Error> {
        match Self::load(&Self::sidecar_path(project_path)) {
            Ok(histories) => Ok(histories),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let old_stem = state::legacy_stem_history_path(project_path);
                if old_stem.exists() {
                    return Err(old_layout_error(&old_stem));
                }
                Ok(Self::default())
            }
            Err(e) => Err(e),
        }
    }

    fn load_without_migration(project_path: &Path) -> Result<Self, std::io::Error> {
        match Self::load(&Self::sidecar_path(project_path)) {
            Ok(histories) => Ok(histories),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let old_stem = state::legacy_stem_history_path(project_path);
                if old_stem.exists() {
                    return Err(old_layout_error(&old_stem));
                }
                let legacy = state::legacy_history_path(project_path);
                match Self::load(&legacy) {
                    Ok(histories) => Ok(histories),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
                    Err(e) => Err(e),
                }
            }
            Err(e) => Err(e),
        }
    }

    fn load_project_or_empty(project_path: &Path) -> Result<Self, std::io::Error> {
        Self::load_without_migration(project_path)
    }

    fn save(&self, path: &Path) -> Result<(), std::io::Error> {
        let mut json = serde_json::to_string_pretty(&self.state())?;
        json.push('\n');
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        state::create_private_dir(dir)?;
        let tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.as_file().write_all(json.as_bytes())?;
        tmp.persist(path).map_err(|e| e.error)?;
        Ok(())
    }

    fn load(path: &Path) -> Result<Self, std::io::Error> {
        let text = std::fs::read_to_string(path)?;
        // Read the version before the body: a pre-v28 sidecar has no
        // `stacks`, and the refusal must name the version rather than fail
        // as a missing field.
        let probe: VersionProbe = serde_json::from_str(&text)
            .map_err(|e| std::io::Error::other(format!("corrupt history file: {e}")))?;
        if probe.version != HISTORY_VERSION {
            return Err(std::io::Error::other(format!(
                "history version {} unsupported (this build reads v{HISTORY_VERSION}); \
                 back up the sidecar and run `nile project migrate` to reset it",
                probe.version
            )));
        }
        let state: HistoriesState = serde_json::from_str(&text)
            .map_err(|e| std::io::Error::other(format!("corrupt history file: {e}")))?;
        Ok(Self::restore(state))
    }
}
