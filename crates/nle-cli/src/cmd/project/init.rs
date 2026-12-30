//! Project creation, defaults and the history-resetting save.

use super::*;
use nle_store::prelude::*;

use crate::session::WriteGuard;

pub(crate) fn resolve_default_project(cwd: &Path) -> Result<std::path::PathBuf> {
    Ok(state::load_default_project(cwd)?.unwrap_or_else(|| std::path::PathBuf::from("nile.json")))
}

/// `nile default [FILE]`: show or set the directory's default project.
pub(crate) fn cmd_default(cwd: &Path, file: Option<&Path>, unset: bool) -> Result<()> {
    if unset && file.is_some() {
        bail!("use either a FILE or --unset, not both");
    }
    let config = state::config_path(cwd);
    if unset {
        state::save_default_project(cwd, None)?;
        say!("default project: nile.json (fallback)");
        return Ok(());
    }
    if let Some(file) = file {
        state::save_default_project(cwd, Some(file))?;
        say!("✓ default project: {}", file.display());
        return Ok(());
    }
    match state::load_default_project(cwd)? {
        Some(project) => say!("default project: {}", project.display()),
        None => say!("default project: nile.json (fallback)"),
    }
    say!("config: {}", config.display());
    Ok(())
}

pub(crate) fn cmd_init(path: &Path, force: bool) -> Result<()> {
    if path.exists() && !force {
        bail!(
            "{} already exists (use --force to overwrite)",
            path.display()
        );
    }
    save_and_reset_history(&Project::new(), path, None)?;
    say!("✓ created {}", path.display());
    Ok(())
}

/// Save the project after an out-of-band write and drop the undo sidecar: a
/// CLI write re-baselines the project, so any persisted stack no longer
/// matches it (the next TUI session starts fresh rather than refusing every
/// undo). See AGENTS.md "Compatibility: none, by design".
pub(crate) fn save_and_reset_history(
    project: &Project,
    path: &Path,
    guard: Option<&WriteGuard>,
) -> Result<()> {
    if let Some(guard) = guard {
        guard.check(path)?;
    }
    // Through Document so the clamp-before-save rule holds on this path too;
    // callers that print clamp notes have already done the same clamp.
    // A rebuild replaces the payload but must not rewind the revision: carry
    // the on-disk one forward, or a compare-and-swap client that read the old
    // file would match the new one and its write would be accepted against a
    // different model. An absent or unreadable file has nothing to carry.
    let mut project = project.clone();
    if let Ok(existing) = Project::load(path) {
        project.revision = project.revision.max(existing.revision);
    }
    let (mut doc, _) = Document::rebuild(project);
    // Drop the old stack before replacing the project: a failed sidecar removal
    // aborts without pairing the new project with stale undo entries.
    doc.reset_history(path)?;
    doc.save(path)?;
    log::line(&format!("saved {} (undo history reset)", path.display()));
    Ok(())
}
