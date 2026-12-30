//! Shared filesystem rules for the expert-owned state directories.
//!
//! Every write goes through one atomic rename and every path is checked
//! against the workspace root before a file is opened. Keeping the rules in
//! one module means the artifact store and the case registry cannot drift.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use thiserror::Error;

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Why an expert-owned state file was refused or could not be written.
#[derive(Debug, Error)]
pub enum StoreError {
    /// A path is absolute, contains `..`, or escapes the workspace.
    #[error("{0}")]
    Invalid(String),
    /// A filesystem operation failed.
    #[error("{path}: {detail}")]
    Io {
        /// The path involved.
        path: PathBuf,
        /// The operating-system error.
        detail: String,
    },
    /// A stored JSON document did not parse.
    #[error("{path}: {detail}")]
    Json {
        /// The file that failed to parse.
        path: PathBuf,
        /// The parser's message.
        detail: String,
    },
    /// A case id is already registered.
    #[error("case {0:?} already exists")]
    Exists(String),
    /// A case id is not registered.
    #[error("case {0:?} not found")]
    NotFound(String),
}

/// Create `path` if needed and return its canonical form.
pub(crate) fn ensure_dir(path: &Path) -> Result<PathBuf, StoreError> {
    fs::create_dir_all(path).map_err(|error| io(path, error))?;
    fs::canonicalize(path).map_err(|error| io(path, error))
}

/// Create `dir` only after checking every symlink on its path; returns the
/// canonical directory. The leaf itself may never be a symlink. An ancestor
/// symlink is accepted only when its resolved target stays inside the
/// canonical directory that contains the link, which allows trusted system
/// links such as `/var -> private/var` while still refusing an untrusted
/// `root/link/nested` whose link escapes its parent (and would let
/// `create_dir_all` make directories outside the tree).
pub(crate) fn ensure_plain_dir(dir: &Path) -> Result<PathBuf, StoreError> {
    let absolute = if dir.is_absolute() {
        dir.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|error| io(dir, error))?
            .join(dir)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    let mut prefix = PathBuf::new();
    for component in normalized.components() {
        prefix.push(component.as_os_str());
        match fs::symlink_metadata(&prefix) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                if prefix == normalized {
                    return Err(StoreError::Invalid(format!(
                        "state path {} is a symlink",
                        dir.display()
                    )));
                }
                let parent = prefix.parent().ok_or_else(|| {
                    StoreError::Invalid(format!(
                        "state path {} has a symlinked ancestor {}",
                        dir.display(),
                        prefix.display()
                    ))
                })?;
                let canonical_parent =
                    fs::canonicalize(parent).map_err(|error| io(parent, error))?;
                let canonical_target = fs::canonicalize(&prefix).map_err(|error| {
                    StoreError::Invalid(format!(
                        "state path {} has an unresolvable symlinked ancestor {}: {error}",
                        dir.display(),
                        prefix.display()
                    ))
                })?;
                if !canonical_target.starts_with(&canonical_parent) {
                    return Err(StoreError::Invalid(format!(
                        "state path {} has a symlinked ancestor {}",
                        dir.display(),
                        prefix.display()
                    )));
                }
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(io(&prefix, error)),
        }
    }
    ensure_dir(&normalized)
}

/// FNV-1a 64 as 16 lowercase hex digits.
///
/// The address names local content; it is not a cryptographic digest. The
/// same hand-rolled function backs nile's analysis store, so an expert can
/// compare fingerprints without another dependency.
pub fn fingerprint(bytes: &[u8]) -> String {
    format!("{:016x}", fnv1a64(bytes))
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// A safe relative path: no root, prefix, `..`, or empty result.
pub(crate) fn normalize_relative(path: &Path) -> Result<PathBuf, StoreError> {
    if path.as_os_str().is_empty() {
        return Err(StoreError::Invalid("a state path must not be empty".into()));
    }
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(name) => clean.push(name),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(StoreError::Invalid(format!(
                    "state path {path:?} must stay relative and inside the workspace"
                )));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(StoreError::Invalid(format!(
            "state path {path:?} names no file"
        )));
    }
    Ok(clean)
}

/// Resolve `relative` under the canonical `root`, creating parents when
/// asked. The final parent is canonicalized so a symlinked directory cannot
/// escape; a symlinked final file is refused (rename would replace it, but
/// reading through it would not).
pub(crate) fn safe_target(
    root: &Path,
    relative: &Path,
    create_parents: bool,
) -> Result<PathBuf, StoreError> {
    let relative = normalize_relative(relative)?;
    let parent_relative = relative
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new(""));
    let parent = root.join(parent_relative);
    let parent = if create_parents {
        ensure_dir_inside(root, &parent)?
    } else {
        let parent = fs::canonicalize(&parent).map_err(|error| io(&parent, error))?;
        if !parent.starts_with(root) {
            return Err(StoreError::Invalid(format!(
                "state path {relative:?} escapes the workspace"
            )));
        }
        parent
    };
    let file_name = relative
        .file_name()
        .ok_or_else(|| StoreError::Invalid(format!("state path {relative:?} names no file")))?;
    let target = parent.join(file_name);
    if let Ok(metadata) = fs::symlink_metadata(&target)
        && metadata.file_type().is_symlink()
    {
        return Err(StoreError::Invalid(format!(
            "state path {relative:?} is a symlink"
        )));
    }
    Ok(target)
}

/// Canonicalize `project_root` and create `workspace` only when it stays
/// inside it. This is the one door an expert uses before writing artifacts:
/// a symlinked `experts/<name>` (or a symlinked ancestor) is refused before
/// `create_dir_all` can escape the project.
pub fn workspace_inside(project_root: &Path, workspace: &Path) -> Result<PathBuf, StoreError> {
    let root = fs::canonicalize(project_root).map_err(|error| io(project_root, error))?;
    let workspace = ensure_dir_inside(&root, workspace)?;
    if !workspace.starts_with(&root) {
        return Err(StoreError::Invalid(format!(
            "expert workspace {} escapes {}",
            workspace.display(),
            root.display()
        )));
    }
    Ok(workspace)
}

/// Create `dir` only after proving its nearest existing ancestor is inside
/// `root`; returns the canonical directory. This refuses a symlinked parent
/// before `create_dir_all` can make directories outside the store.
///
/// The order matters: `create_dir_all` followed by a canonicalization check
/// has already created the outside directories. The kit uses this for its
/// `runs/` and `cases/` stores, and experts use it for workspace-owned paths
/// such as CV frame outputs and contact-sheet outputs, so parent creation
/// stays inside the workspace; nile still owns final rendering and project
/// files.
pub fn ensure_dir_inside(root: &Path, dir: &Path) -> Result<PathBuf, StoreError> {
    let mut existing = dir;
    while !existing.exists() {
        existing = existing.parent().ok_or_else(|| {
            StoreError::Invalid(format!(
                "state path {} has no existing ancestor",
                dir.display()
            ))
        })?;
    }
    let canonical = fs::canonicalize(existing).map_err(|error| io(existing, error))?;
    if !canonical.starts_with(root) {
        return Err(StoreError::Invalid(format!(
            "state path {} escapes the workspace",
            dir.display()
        )));
    }
    fs::create_dir_all(dir).map_err(|error| io(dir, error))?;
    let canonical = fs::canonicalize(dir).map_err(|error| io(dir, error))?;
    if !canonical.starts_with(root) {
        return Err(StoreError::Invalid(format!(
            "state path {} escapes the workspace",
            dir.display()
        )));
    }
    Ok(canonical)
}

/// Write `bytes` to `root/relative` via a temporary sibling and one rename.
pub(crate) fn atomic_write(
    root: &Path,
    relative: &Path,
    bytes: &[u8],
) -> Result<PathBuf, StoreError> {
    let target = safe_target(root, relative, true)?;
    let parent = target
        .parent()
        .ok_or_else(|| StoreError::Invalid(format!("state path {relative:?} has no parent")))?;
    let file_name = target
        .file_name()
        .ok_or_else(|| StoreError::Invalid(format!("state path {relative:?} names no file")))?;

    let mut temp = None;
    for _ in 0..16 {
        let candidate = parent.join(temp_name(file_name));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(mut file) => {
                let write = file
                    .write_all(bytes)
                    .and_then(|()| file.sync_all())
                    .map_err(|error| io(&candidate, error));
                drop(file);
                if let Err(error) = write {
                    let _ = fs::remove_file(&candidate);
                    return Err(error);
                }
                temp = Some(candidate);
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(io(&candidate, error)),
        }
    }
    let temp = temp.ok_or_else(|| StoreError::Io {
        path: target.clone(),
        detail: "could not create a unique temporary file".into(),
    })?;

    if let Err(error) = fs::rename(&temp, &target) {
        let _ = fs::remove_file(&temp);
        return Err(io(&target, error));
    }
    // Best effort: the rename is already the publish point. A directory sync
    // makes the entry durable on filesystems that support it.
    if let Ok(directory) = File::open(parent) {
        let _ = directory.sync_all();
    }
    Ok(target)
}

/// Read `root/relative` after the same path and symlink checks.
pub(crate) fn safe_read(root: &Path, relative: &Path) -> Result<Vec<u8>, StoreError> {
    let target = safe_target(root, relative, false)?;
    fs::read(&target).map_err(|error| io(&target, error))
}

fn temp_name(file_name: &OsStr) -> OsString {
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let mut name = OsString::from(".");
    name.push(file_name);
    name.push(format!(".{}.{sequence}.tmp", std::process::id()));
    name
}

fn io(path: &Path, error: std::io::Error) -> StoreError {
    StoreError::Io {
        path: path.to_path_buf(),
        detail: error.to_string(),
    }
}

/// Unix epoch milliseconds, the store's timestamp unit.
pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnv_matches_the_known_vectors() {
        assert_eq!(fingerprint(b""), "cbf29ce484222325");
        assert_eq!(fingerprint(b"hello"), "a430d84680aabd0b");
    }

    #[test]
    fn relative_paths_reject_escapes() {
        for path in ["../x", "/x", "a/../../x", "a//../x"] {
            assert!(normalize_relative(Path::new(path)).is_err(), "{path}");
        }
        assert_eq!(
            normalize_relative(Path::new("./a/b")).unwrap(),
            PathBuf::from("a/b")
        );
    }
}
