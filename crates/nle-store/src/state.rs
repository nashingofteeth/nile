//! Per-project state paths.
//!
//! A project keeps its history, clipboard, and disposable render cache in a
//! hidden `.nile/<project-id>/` directory beside the project file. Keeping
//! them together makes one project self-contained and lets the proxy cache be
//! pruned per project instead of globally.
//!
//! The directory id is `project-<file name>`. A file name is unique inside
//! its directory, while the stem is not: `a.json` and `a.bak` share one, so
//! two projects would clobber each other's history. The `project-` prefix
//! keeps a project named `config.json` out of `.nile/config.json`. A
//! symlinked project file and its target canonicalize to the same path, so
//! both spellings still share one history, clipboard and socket. A project
//! that does not exist yet (`init`) keeps the literal typed path until it
//! does.
//!
//! Old `.nile/<stem>/` history is refused, not silently read: an old undo
//! stack must not look like an empty one, and `nile project migrate` backs it
//! up before removing it. A stale directory whose old stem already equals the
//! new `project-<file name>` key is ordinary state, not merged.

use std::ffi::{OsStr, OsString};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Hidden directory that holds per-project state.
pub const STATE_DIR: &str = ".nile";
/// Name of the directory-level config file inside [`STATE_DIR`].
pub const CONFIG_FILE: &str = "config.json";

/// Directory holding all state for one project:
/// `foo/nile.json` → `foo/.nile/project-nile.json/`.
///
/// An existing path resolves to its absolute real path first, so relative and
/// symlinked spellings (`alias.json → foo/nile.json`) all land in the same
/// directory. The key is the file name, not the stem alone: `a.json` and
/// `a.bak` are different projects and must not share a history. A path that
/// does not exist yet — `init`, synthetic callers — keeps the literal
/// `<parent>/.nile/<key>`.
pub fn state_dir(project_path: &Path) -> PathBuf {
    let real = std::fs::canonicalize(project_path).ok();
    let project_path = real.as_deref().unwrap_or(project_path);
    let parent = project_path.parent().filter(|p| !p.as_os_str().is_empty());
    let key = state_key(project_path);
    match parent {
        Some(parent) => parent.join(STATE_DIR).join(key),
        None => PathBuf::from(STATE_DIR).join(key),
    }
}

/// Longest state-key component. Linux caps one path component at 255 bytes;
/// 240 keeps the key (prefix + name, or prefix + a truncated prefix + a
/// 16-hex hash) under that cap with a little slack. Sibling files are
/// separate components inside the directory.
const MAX_KEY_BYTES: usize = 240;

/// The collision-resistant directory name for `project_path`: the file name
/// with a `project-` prefix. File names are unique inside one directory; the
/// prefix keeps `.nile/config.json` free for the directory config. FNV is
/// collision-resistant, not collision-free.
///
/// A file name long enough to overflow one path component is truncated at a
/// char boundary and tagged with a 16-hex FNV-1a of the full name, so two
/// long same-stem projects still get different keys.
fn state_key(project_path: &Path) -> OsString {
    let name = project_path
        .file_name()
        .unwrap_or_else(|| OsStr::new("project"));
    let mut key = OsString::from("project-");
    if key.len() + name.len() <= MAX_KEY_BYTES {
        key.push(name);
        return key;
    }
    // Hash the byte-exact name: `to_string_lossy` maps distinct non-UTF-8
    // names to the same replacement characters, collapsing their keys.
    let suffix = format!("-{:016x}", fnv1a64(name.as_encoded_bytes()));
    let name = name.to_string_lossy();
    let budget = MAX_KEY_BYTES
        .saturating_sub(key.len())
        .saturating_sub(suffix.len());
    let mut end = budget.min(name.len());
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    key.push(&name[..end]);
    key.push(suffix);
    key
}

/// FNV-1a over the bytes, used only to disambiguate truncated state keys.
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Durable undo/redo stacks for the project.
pub fn history_path(project_path: &Path) -> PathBuf {
    state_dir(project_path).join("history.json")
}

/// The shared yank/paste register for the project.
pub fn clipboard_path(project_path: &Path) -> PathBuf {
    state_dir(project_path).join("clipboard.json")
}

/// Disposable render/proxy cache for the project.
pub fn cache_dir(project_path: &Path) -> PathBuf {
    state_dir(project_path).join("cache")
}

/// Durable render jobs and their project snapshots.
pub fn jobs_dir(project_path: &Path) -> PathBuf {
    state_dir(project_path).join("jobs")
}

/// Unix socket the live protocol server listens on. `sun_path` caps the whole
/// path at roughly 108 bytes on Linux, so a very deep project tree fails at
/// bind with a clear "file name too long" error.
pub fn session_socket_path(project_path: &Path) -> PathBuf {
    state_dir(project_path).join("session.sock")
}

/// Startup lock beside the socket. It serializes stale-socket cleanup and
/// bind; a killed server leaves it behind for the next start to recognize.
pub fn session_lock_path(project_path: &Path) -> PathBuf {
    state_dir(project_path).join("serve.lock")
}

/// Directory-level config (`.nile/config.json` in the current directory).
pub fn config_path(cwd: &Path) -> PathBuf {
    cwd.join(STATE_DIR).join(CONFIG_FILE)
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Config {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    default_project: Option<PathBuf>,
}

/// The directory's configured default project, if any.
pub fn load_default_project(cwd: &Path) -> std::io::Result<Option<PathBuf>> {
    let text = match std::fs::read_to_string(config_path(cwd)) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let config: Config = serde_json::from_str(&text)
        .map_err(|e| std::io::Error::other(format!("corrupt .nile/config.json: {e}")))?;
    Ok(config.default_project.filter(|p| !p.as_os_str().is_empty()))
}

/// Set or clear the directory's default project. The path is stored as
/// given; a relative path is relative to this directory.
pub fn save_default_project(cwd: &Path, project: Option<&Path>) -> std::io::Result<()> {
    let path = config_path(cwd);
    let Some(project) = project else {
        return match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        };
    };
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(dir)?;
    let mut json = serde_json::to_string_pretty(&Config {
        default_project: Some(project.to_path_buf()),
    })
    .map_err(|e| std::io::Error::other(format!("config serialize: {e}")))?;
    json.push('\n');
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(json.as_bytes())?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

/// Create a state directory owner-only. History, clipboard and analysis are
/// private; a permissive umask must not expose the directory even for a
/// one-shot CLI write that never acquires a session lock. Only `Unsupported`
/// (filesystems with no POSIX ownership such as exFAT/FAT/SMB) is
/// best-effort; `PermissionDenied` must refuse because the socket/sidecar
/// privacy guarantee cannot be met.
pub fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    create_private_dir_with(dir, |dir| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
        }
        #[cfg(not(unix))]
        {
            let _ = dir;
            Ok(())
        }
    })
}

/// [`create_private_dir`] with the chmod operation injected, so a
/// filesystem that rejects it (exFAT/FAT/SMB) is testable without the mount.
fn create_private_dir_with(
    dir: &Path,
    chmod: impl FnOnce(&Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    match chmod(dir) {
        Ok(()) => Ok(()),
        // No POSIX ownership to restrict: the lock/path must still work.
        Err(error) if error.kind() == std::io::ErrorKind::Unsupported => Ok(()),
        Err(error) => Err(error),
    }
}

/// The pre-state-directory adjacent history sidecar, resolved beside the
/// real project file so symlink spellings share it.
pub fn legacy_history_path(project_path: &Path) -> PathBuf {
    legacy_adjacent(project_path, "history.json")
}

pub(crate) fn legacy_clipboard_path(project_path: &Path) -> PathBuf {
    legacy_adjacent(project_path, "clipboard.json")
}

/// The pre-state-directory adjacent sidecar beside the **real** file, so a
/// symlink alias finds the same legacy source as its target.
fn legacy_adjacent(project_path: &Path, extension: &str) -> PathBuf {
    let real = std::fs::canonicalize(project_path).ok();
    real.as_deref()
        .unwrap_or(project_path)
        .with_extension(extension)
}
/// The old `.nile/<stem>/history.json` layout. It predates the keyed
/// `project-<file name>` directory and is not read silently: an old undo
/// stack must be refused (and `nile project migrate` backs it up) rather than
/// mistaken for an empty one.
pub fn legacy_stem_history_path(project_path: &Path) -> PathBuf {
    let real = std::fs::canonicalize(project_path).ok();
    let project_path = real.as_deref().unwrap_or(project_path);
    let parent = project_path.parent().filter(|p| !p.as_os_str().is_empty());
    let stem = project_path
        .file_stem()
        .unwrap_or_else(|| OsStr::new("project"));
    let base = match parent {
        Some(parent) => parent.join(STATE_DIR),
        None => PathBuf::from(STATE_DIR),
    };
    base.join(stem).join("history.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_lives_beside_the_project_in_a_keyed_directory() {
        let p = Path::new("/videos/trip/nile.json");
        let dir = state_dir(p);
        assert_eq!(dir, Path::new("/videos/trip/.nile/project-nile.json"));
        assert_eq!(history_path(p), dir.join("history.json"));
        assert_eq!(clipboard_path(p), dir.join("clipboard.json"));
        assert_eq!(cache_dir(p), dir.join("cache"));
        assert_eq!(session_socket_path(p), dir.join("session.sock"));
        assert_eq!(session_lock_path(p), dir.join("serve.lock"));
    }

    #[test]
    fn a_bare_project_name_uses_the_current_directory() {
        let dir = state_dir(Path::new("nile.json"));
        assert_eq!(dir, Path::new(".nile/project-nile.json"));
        assert_eq!(
            history_path(Path::new("nile.json")),
            dir.join("history.json")
        );
    }

    #[test]
    fn two_projects_with_the_same_stem_do_not_share_state() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.json");
        let b = dir.path().join("a.bak");
        let c = dir.path().join("trip");
        let d = dir.path().join("trip.json");
        for path in [&a, &b, &c, &d] {
            std::fs::write(path, "{}").unwrap();
        }
        assert_ne!(state_dir(&a), state_dir(&b), "a.json and a.bak collided");
        assert_ne!(state_dir(&c), state_dir(&d), "trip and trip.json collided");
        assert_eq!(state_dir(&a).parent(), state_dir(&b).parent());
    }

    #[test]
    fn a_long_project_name_still_gets_a_writable_state_dir() {
        let dir = tempfile::tempdir().unwrap();
        // 245 bytes: over the 240-byte key budget once `project-` is added.
        let long = format!("{}.json", "x".repeat(240));
        let long_path = dir.path().join(&long);
        let sibling = dir.path().join(format!("{}.bak", "x".repeat(240)));
        std::fs::write(&long_path, "{}").unwrap();
        std::fs::write(&sibling, "{}").unwrap();

        let state = state_dir(&long_path);
        let key = state.file_name().unwrap();
        assert!(key.len() < 250, "key must fit one component: {key:?}");
        std::fs::create_dir_all(&state).unwrap();

        // The same 240-byte stem and truncated prefix, different tail: the
        // hash of the whole file name must keep the two keys apart.
        assert_ne!(state_dir(&sibling), state, "long same-stem keys collided");
    }

    #[cfg(unix)]
    #[test]
    fn a_long_non_utf8_project_name_gets_a_distinct_key() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt as _;

        let dir = tempfile::tempdir().unwrap();
        let name = |tail: u8| {
            let mut bytes = vec![b'x'; 236];
            bytes.push(tail);
            bytes.extend_from_slice(b".json");
            assert_eq!(bytes.len(), 242);
            dir.path().join(OsString::from_vec(bytes))
        };
        let a = name(0xff);
        let b = name(0xfe);
        // Do not create the files: APFS rejects invalid UTF-8 names, and the
        // key is computed from the literal path when canonicalize has no file.
        assert_ne!(
            state_dir(&a),
            state_dir(&b),
            "the byte-exact name must be hashed, not its lossy form"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_project_file_shares_the_real_state_directory() {
        let dir = tempfile::tempdir().unwrap();
        let real_dir = dir.path().join("real");
        std::fs::create_dir_all(&real_dir).unwrap();
        let real = real_dir.join("nile.json");
        std::fs::write(&real, "{}").unwrap();
        let alias = dir.path().join("alias.json");
        std::os::unix::fs::symlink(&real, &alias).unwrap();

        assert_eq!(state_dir(&alias), state_dir(&real));
        // `tempfile` may hand back /var/... where the real path is /private/var
        // (macOS), so compare against the canonical parent, not `dir.path()`.
        let canonical_real_dir = std::fs::canonicalize(&real_dir).unwrap();
        assert_eq!(
            state_dir(&alias),
            canonical_real_dir.join(".nile/project-nile.json")
        );
    }

    #[test]
    fn the_directory_config_round_trips_its_default_project() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load_default_project(dir.path()).unwrap(), None);
        save_default_project(dir.path(), Some(Path::new("shows/trip.json"))).unwrap();
        assert_eq!(
            load_default_project(dir.path()).unwrap(),
            Some(PathBuf::from("shows/trip.json"))
        );
        save_default_project(dir.path(), None).unwrap();
        assert_eq!(load_default_project(dir.path()).unwrap(), None);
    }

    #[test]
    fn a_corrupt_config_is_an_error_not_a_silent_fallback() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(STATE_DIR)).unwrap();
        std::fs::write(config_path(dir.path()), "{not json").unwrap();
        assert!(load_default_project(dir.path()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_project_file_shares_the_adjacent_history_path() {
        let dir = tempfile::tempdir().unwrap();
        let real_dir = dir.path().join("real");
        std::fs::create_dir_all(&real_dir).unwrap();
        let real = real_dir.join("nile.json");
        std::fs::write(&real, "{}").unwrap();
        let alias = dir.path().join("alias.json");
        std::os::unix::fs::symlink(&real, &alias).unwrap();
        assert_eq!(legacy_history_path(&alias), legacy_history_path(&real));
    }

    #[test]
    fn create_private_dir_treats_unsupported_chmod_as_best_effort_only() {
        use std::io::{Error, ErrorKind};

        let dir = tempfile::tempdir().unwrap().path().join("state");
        create_private_dir_with(&dir, |_| Err(Error::from(ErrorKind::Unsupported)))
            .expect("Unsupported chmod is best-effort");
        assert!(dir.is_dir(), "the directory is still created");
        for kind in [ErrorKind::PermissionDenied, ErrorKind::Other] {
            let dir = tempfile::tempdir().unwrap().path().join("state");
            assert!(
                create_private_dir_with(&dir, |_| Err(Error::from(kind))).is_err(),
                "{kind:?} must not pretend the directory is private"
            );
        }
    }

    #[test]
    fn unsetting_default_reports_a_config_removal_failure() {
        let dir = tempfile::tempdir().unwrap();
        // A directory at the config path makes remove_file fail (EISDIR).
        std::fs::create_dir_all(config_path(dir.path())).unwrap();
        assert!(save_default_project(dir.path(), None).is_err());
    }
}
