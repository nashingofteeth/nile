//! The yank register sidecar: one or more segments plus, for clips, the asset
//! paths they came from. Convenience state — a missing or version-skewed file
//! reads as empty.

use std::path::{Path, PathBuf};

use nle_core::action::{REGISTER_VERSION, Register, RegisterEntry};
use nle_core::timeline::Segment;
use serde::{Deserialize, Serialize};

use crate::state;

#[derive(Debug, Serialize, Deserialize)]
struct RegisterFile {
    version: u32,
    entries: Vec<RegisterEntryFile>,
}

#[derive(Debug, Serialize, Deserialize)]
struct RegisterEntryFile {
    segment: Segment,
    #[serde(default)]
    path: Option<PathBuf>,
}

/// The register sidecar for a project (`nile.json` →
/// `.nile/project-nile.json/clipboard.json`).
pub fn register_path(project_path: &Path) -> PathBuf {
    state::clipboard_path(project_path)
}

/// The yanked segments a project's register holds, if any. A legacy adjacent
/// sidecar is copied into the state directory on this read.
pub fn load_register(project_path: &Path) -> Option<Register> {
    load_register_with(project_path, true)
}

/// Like [`load_register`], but reads a legacy sidecar without copying it into
/// the state directory. Sessions and diagnostics (`edit --dump`) use this so
/// loading or refusing a command never writes; the first register write
/// migrates the legacy value atomically through [`save_register`].
pub fn load_register_without_migration(project_path: &Path) -> Option<Register> {
    load_register_with(project_path, false)
}

fn load_register_with(project_path: &Path, migrate: bool) -> Option<Register> {
    let path = register_path(project_path);
    let mut legacy = None;
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let old = state::legacy_clipboard_path(project_path);
            let text = std::fs::read_to_string(&old).ok()?;
            legacy = Some(old);
            text
        }
        Err(_) => return None,
    };
    let file: RegisterFile = serde_json::from_str(&text).ok()?;
    if file.version != REGISTER_VERSION || file.entries.is_empty() {
        return None;
    }
    if migrate && legacy.is_some() {
        copy_legacy_private(&path, &text);
    }
    Some(Register {
        entries: file
            .entries
            .into_iter()
            .map(|entry| RegisterEntry {
                segment: entry.segment,
                path: entry.path,
            })
            .collect(),
    })
}

/// Persist the register; `None` (or an empty range) clears it, and the file
/// goes away. Atomic, like the project save — a crash can't leave half a
/// register.
pub fn save_register(project_path: &Path, register: Option<&Register>) -> std::io::Result<()> {
    use std::io::Write as _;
    let path = register_path(project_path);
    let Some(register) = register.filter(|register| !register.entries.is_empty()) else {
        remove_if_present(&path)?;
        remove_if_present(&state::legacy_clipboard_path(project_path))?;
        return Ok(());
    };
    let file = RegisterFile {
        version: REGISTER_VERSION,
        entries: register
            .entries
            .iter()
            .map(|entry| RegisterEntryFile {
                segment: entry.segment.clone(),
                path: entry.path.clone(),
            })
            .collect(),
    };
    let mut json = serde_json::to_string_pretty(&file)
        .map_err(|e| std::io::Error::other(format!("register serialize: {e}")))?;
    json.push('\n');
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    state::create_private_dir(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(json.as_bytes())?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

fn remove_if_present(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Copy a legacy adjacent register atomically into the private state
/// directory. Best-effort like the migration it serves; the temp file keeps
/// the private 0600 mode instead of inheriting the old file's permissions.
fn copy_legacy_private(path: &Path, text: &str) {
    use std::io::Write as _;
    let Some(parent) = path.parent() else {
        return;
    };
    let dir = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    if state::create_private_dir(dir).is_err() {
        return;
    }
    let Ok(mut tmp) = tempfile::NamedTempFile::new_in(dir) else {
        return;
    };
    if tmp.write_all(text.as_bytes()).is_err() {
        return;
    }
    let _ = tmp.persist(path);
}
