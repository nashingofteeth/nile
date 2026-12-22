//! Transaction helpers for `nile project migrate`: backup, rollback and
//! atomic restoration of the project/history files around an explicit format
//! rewrite.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use nle_core::edit::{HISTORY_VERSION, Histories};
use serde_json::Value;
use tempfile::NamedTempFile;

/// One history sidecar a migration backs up and resets.
pub(super) struct HistoryReset {
    path: PathBuf,
    version: u64,
    force: bool,
    backup: Option<PathBuf>,
    removed: bool,
}

impl HistoryReset {
    /// Read-only plan of the history sidecars to reset. An incompatible sidecar
    /// that cannot even be read is refused before any file is touched.
    pub(super) fn plan(project_path: &Path) -> Result<Vec<Self>> {
        let mut resets = Vec::new();
        for (path, force) in [
            (Histories::sidecar_path(project_path), false),
            (
                nle_core::state::legacy_stem_history_path(project_path),
                true,
            ),
            (nle_core::state::legacy_history_path(project_path), false),
        ] {
            let text = match std::fs::read_to_string(&path) {
                Ok(text) => text,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(error).with_context(|| format!("read history {}", path.display()));
                }
            };
            let version = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|value| value.get("version").and_then(Value::as_u64))
                .unwrap_or(0);
            if !force && version >= u64::from(HISTORY_VERSION) {
                continue;
            }
            resets.push(Self {
                path,
                version,
                force,
                backup: None,
                removed: false,
            });
        }
        Ok(resets)
    }

    /// Create every backup before anything is changed; on failure remove the
    /// backups made so far and leave all originals intact.
    pub(super) fn backup_all(resets: &mut [Self]) -> Result<()> {
        for reset in resets.iter_mut() {
            match backup_file(&reset.path, &format!("v{}", reset.version)) {
                Ok(backup) => reset.backup = Some(backup),
                Err(error) => {
                    Self::cleanup_backups(resets);
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    /// Remove the planned originals. The caller must call [`Self::rollback`]
    /// on error (an outer transaction may also restore its project file).
    pub(super) fn remove_all(resets: &mut [Self]) -> Result<()> {
        for reset in resets.iter_mut() {
            std::fs::remove_file(&reset.path)
                .with_context(|| format!("remove incompatible history {}", reset.path.display()))?;
            reset.removed = true;
        }
        Ok(())
    }

    /// Remove backups created by a failed attempt that removed nothing.
    pub(super) fn cleanup_backups(resets: &mut [Self]) {
        for reset in resets.iter_mut() {
            if let Some(backup) = reset.backup.take() {
                let _ = std::fs::remove_file(backup);
            }
        }
    }

    /// Restore any removed histories from their backups and drop every backup
    /// created by the attempt, returning to the pre-transaction disk state.
    pub(super) fn rollback(resets: &mut [Self]) {
        for reset in resets.iter_mut().rev() {
            if reset.removed
                && let Some(backup) = &reset.backup
            {
                let _ = std::fs::copy(backup, &reset.path);
            }
            reset.removed = false;
            if let Some(backup) = reset.backup.take() {
                let _ = std::fs::remove_file(backup);
            }
        }
    }

    /// User-facing success lines, printed only after the transaction commits.
    pub(super) fn notices(resets: &[Self]) -> Vec<String> {
        resets
            .iter()
            .filter_map(|reset| {
                let backup = reset.backup.as_ref()?;
                if reset.force {
                    Some(format!(
                        "old-layout history at {}; backed up to {} and reset",
                        reset.path.display(),
                        backup.display()
                    ))
                } else {
                    Some(format!(
                        "history v{} is incompatible with v{HISTORY_VERSION}; backed up to {} and reset",
                        reset.version,
                        backup.display()
                    ))
                }
            })
            .collect()
    }
}

/// Copy `path` to the next free `<path>.<tag>.bak[.N]`. A failed copy removes
/// any partial destination it created.
pub(super) fn backup_file(path: &Path, tag: &str) -> Result<PathBuf> {
    let mut candidate = path.as_os_str().to_os_string();
    candidate.push(format!(".{tag}.bak"));
    let mut candidate = PathBuf::from(candidate);
    let mut n = 1;
    while candidate.exists() {
        let mut next = path.as_os_str().to_os_string();
        next.push(format!(".{tag}.bak.{n}"));
        candidate = PathBuf::from(next);
        n += 1;
    }
    if let Err(error) = std::fs::copy(path, &candidate) {
        let _ = std::fs::remove_file(&candidate);
        return Err(error)
            .with_context(|| format!("back up {} to {}", path.display(), candidate.display()));
    }
    Ok(candidate)
}

/// Atomically put the original project bytes back after a failed migration,
/// preserving a symlink target and the file's old permissions.
pub(super) fn restore_file(
    path: &Path,
    bytes: &[u8],
    permissions: Option<std::fs::Permissions>,
) -> std::io::Result<()> {
    let real = std::fs::canonicalize(path).ok();
    let target = real.as_deref().unwrap_or(path);
    let dir = target
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut tmp = NamedTempFile::new_in(dir)?;
    tmp.as_file_mut().write_all(bytes)?;
    if let Some(permissions) = permissions {
        std::fs::set_permissions(tmp.path(), permissions)?;
    }
    tmp.persist(target).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rollback_restores_a_removed_history_and_drops_its_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.json");
        std::fs::write(&path, b"{\"version\":28}").unwrap();
        let mut resets = vec![HistoryReset {
            path: path.clone(),
            version: 28,
            force: false,
            backup: None,
            removed: false,
        }];
        HistoryReset::backup_all(&mut resets).unwrap();
        let backup = resets[0].backup.clone().expect("backup");
        HistoryReset::remove_all(&mut resets).unwrap();
        assert!(!path.exists());
        HistoryReset::rollback(&mut resets);
        assert_eq!(std::fs::read(&path).unwrap(), b"{\"version\":28}");
        assert!(!backup.exists(), "rollback dropped the backup");
    }

    #[test]
    fn remove_failure_can_roll_back_removed_histories_and_backups() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("history.json");
        std::fs::write(&first, b"old").unwrap();
        let blocker = dir.path().join("blocker");
        std::fs::create_dir(&blocker).unwrap();
        let first_backup = backup_file(&first, "v28").unwrap();
        let blocker_backup = dir.path().join("blocker.v28.bak");
        std::fs::write(&blocker_backup, b"old").unwrap();
        let mut resets = vec![
            HistoryReset {
                path: first.clone(),
                version: 28,
                force: false,
                backup: Some(first_backup.clone()),
                removed: false,
            },
            HistoryReset {
                path: blocker,
                version: 28,
                force: false,
                backup: Some(blocker_backup.clone()),
                removed: false,
            },
        ];
        HistoryReset::remove_all(&mut resets).expect_err("removing a directory fails");
        assert!(
            !first.exists(),
            "the first sidecar was removed before the failure"
        );
        HistoryReset::rollback(&mut resets);
        assert_eq!(std::fs::read(&first).unwrap(), b"old");
        assert!(!first_backup.exists());
        assert!(!blocker_backup.exists());
    }
}
