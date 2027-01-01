//! Project creation, defaults and the history-resetting save.

use super::*;
use nle_core::edit::Histories;
use nle_store::prelude::*;
use std::path::PathBuf;

use crate::session::WriteGuard;

/// Snapshot every history sidecar the reset will remove, so a failed project
/// save can restore the old undo history with the untouched project. An
/// unreadable existing sidecar aborts the reset before any mutation instead
/// of being omitted from the snapshot and lost.
fn snapshot_history_files(path: &Path) -> Result<Vec<(PathBuf, Vec<u8>)>> {
    let mut files = Vec::new();
    for file in [
        Histories::sidecar_path(path),
        state::legacy_history_path(path),
        state::legacy_stem_history_path(path),
    ] {
        if let Some(bytes) = state::snapshot_file(&file)
            .with_context(|| format!("read history sidecar {}", file.display()))?
        {
            files.push((file, bytes));
        }
    }
    Ok(files)
}

fn restore_history_files(files: &[(PathBuf, Vec<u8>)]) -> std::io::Result<()> {
    let mut first_error = None;
    for (file, bytes) in files {
        if let Err(error) = state::restore_private_file(file, bytes)
            && first_error.is_none()
        {
            first_error = Some(std::io::Error::new(
                error.kind(),
                format!("{}: {error}", file.display()),
            ));
        }
    }
    first_error.map_or(Ok(()), Err)
}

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
    // `symlink_metadata` sees a dangling or looping symlink, which
    // `Path::exists()` follows and reports absent; without `--force` the
    // atomic save would replace that symlink with a regular file.
    if std::fs::symlink_metadata(path).is_ok() && !force {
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
    let history_files = snapshot_history_files(path)?;
    // Drop the old stack before replacing the project: a failed sidecar removal
    // aborts without pairing the new project with stale undo entries.
    doc.reset_history(path)?;
    if let Err(error) = doc.save(path) {
        if let Err(restore) = restore_history_files(&history_files) {
            bail!("{error}; restoring undo history failed: {restore}");
        }
        return Err(error.into());
    }
    log::line(&format!("saved {} (undo history reset)", path.display()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_keeps_history_sidecar_when_save_fails() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nile.json");
        // A directory at the project path makes the atomic save fail after
        // the reset already removed the sidecar.
        std::fs::create_dir(&path).unwrap();
        let sidecar = Histories::sidecar_path(&path);
        std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
        let bytes = b"{\"version\":40,\"stacks\":{}}\n";
        std::fs::write(&sidecar, bytes).unwrap();
        assert!(save_and_reset_history(&Project::new(), &path, None).is_err());
        assert_eq!(std::fs::read(&sidecar).unwrap(), bytes);
    }

    #[cfg(unix)]
    #[test]
    fn init_restores_history_sidecar_owner_only() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nile.json");
        std::fs::create_dir(&path).unwrap();
        let sidecar = Histories::sidecar_path(&path);
        std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
        let bytes = b"{\"version\":40,\"stacks\":{}}\n";
        std::fs::write(&sidecar, bytes).unwrap();
        std::fs::set_permissions(&sidecar, std::fs::Permissions::from_mode(0o644)).unwrap();

        assert!(save_and_reset_history(&Project::new(), &path, None).is_err());
        assert_eq!(std::fs::read(&sidecar).unwrap(), bytes);
        let mode = std::fs::metadata(&sidecar).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "the restored sidecar is owner-only");
    }

    #[cfg(unix)]
    #[test]
    fn init_refuses_reset_when_history_sidecar_is_unreadable() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nile.json");
        let sidecar = Histories::sidecar_path(&path);
        std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
        let bytes = b"{\"version\":40,\"stacks\":{}}\n";
        std::fs::write(&sidecar, bytes).unwrap();
        std::fs::set_permissions(&sidecar, std::fs::Permissions::from_mode(0o000)).unwrap();

        let error = save_and_reset_history(&Project::new(), &path, None)
            .expect_err("an unreadable sidecar aborts init before mutation");
        std::fs::set_permissions(&sidecar, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(
            format!("{error:#}").contains("history sidecar"),
            "{error:#}"
        );
        assert!(!path.exists(), "no project file was written");
        assert_eq!(
            std::fs::read(&sidecar).unwrap(),
            bytes,
            "the unreadable sidecar was not removed"
        );
    }

    #[cfg(unix)]
    #[test]
    fn init_refuses_a_dangling_project_symlink() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dangling.json");
        symlink("missing.json", &path).unwrap();
        let error = cmd_init(&path, false).expect_err("a dangling symlink owns its name");
        assert!(format!("{error:#}").contains("already exists"), "{error:#}");
        assert!(
            std::fs::symlink_metadata(&path)
                .unwrap()
                .file_type()
                .is_symlink(),
            "the dangling symlink must not be replaced"
        );
        assert!(!dir.path().join("missing.json").exists());
        assert!(!dir.path().join(".nile").exists());
    }

    #[cfg(unix)]
    #[test]
    fn init_refuses_a_looping_project_symlink() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.json");
        symlink("b.json", &path).unwrap();
        symlink("a.json", dir.path().join("b.json")).unwrap();
        let error = cmd_init(&path, false).expect_err("a looping symlink owns its name");
        assert!(format!("{error:#}").contains("already exists"), "{error:#}");
        assert!(
            std::fs::symlink_metadata(&path)
                .unwrap()
                .file_type()
                .is_symlink(),
            "the looping symlink must not be replaced"
        );
    }
}
