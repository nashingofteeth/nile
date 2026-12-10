//! The per-project single-writer lock.
//!
//! `nile serve`, a standalone `nile edit` and `nile mcp` all own
//! `.nile/<project-id>/serve.lock` while they run; a TUI attached to a server only
//! uses the server's lock. The file starts with the owner PID and names the
//! owner (`serve`, `tui` or `mcp`), so a later starter can tell a live/starting
//! session from a crash leftover; `scripts/refuse-live-session` reads the same
//! first line.
//!
//! The lock is a guard: [`SessionLock::acquire`] creates it and `Drop` removes
//! it on normal exit, error return and panic unwind. A killed owner leaves it
//! behind, and the next acquire clears a dead PID exactly as `nile serve`
//! always has — one PID policy, not one per front-end.

use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use nle_core::state::{session_lock_path, session_socket_path, state_dir};

/// Which process owns the lock. The live message names it, and the second
/// line of the lock file lets a later starter do the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Owner {
    Serve,
    Tui,
    Mcp,
}

impl Owner {
    fn name(self) -> &'static str {
        match self {
            Self::Serve => "serve",
            Self::Tui => "tui",
            Self::Mcp => "mcp",
        }
    }

    /// A missing/unknown second line is an old serve lock; the PID is the
    /// part that decides whether it is live.
    fn parse(line: &str) -> Self {
        match line.trim() {
            "tui" => Self::Tui,
            "mcp" => Self::Mcp,
            _ => Self::Serve,
        }
    }

    fn live_message(self, project: &Path, pid: u32) -> String {
        match self {
            Self::Serve => format!("serving is starting for {} (pid {pid})", project.display()),
            Self::Tui => format!(
                "a TUI is already editing {} (pid {pid}); quit it before starting another session",
                project.display()
            ),
            Self::Mcp => format!(
                "an MCP session is already editing {} (pid {pid}); quit it before starting another session",
                project.display()
            ),
        }
    }
}

/// The held lock, removed when this value drops.
#[derive(Debug)]
pub(crate) struct SessionLock {
    path: PathBuf,
}

impl SessionLock {
    /// Serialize startup before touching the socket path. The lock's PID lets
    /// a later starter distinguish a live/starting owner from a crash
    /// leftover.
    pub(crate) fn acquire(project_path: &Path, owner: Owner) -> Result<Self> {
        use std::fs;
        use std::io::Write as _;
        use std::os::unix::net::UnixStream;

        let socket = session_socket_path(project_path);
        let lock = session_lock_path(project_path);
        let dir = state_dir(project_path);
        fs::create_dir_all(&dir).context("create the project state directory")?;

        // Write a complete owner file first, then hard-link it into place:
        // the lock is never visible empty, so a starter cannot mistake a
        // just-created lock for a stale leftover.
        let tmp = dir.join(format!(".serve.lock.{}.tmp", std::process::id()));
        {
            let mut file = fs::File::create(&tmp).context("write the session lock")?;
            writeln!(file, "{}", std::process::id()).context("write the session lock")?;
            writeln!(file, "{}", owner.name()).context("write the session lock owner")?;
        }
        for _ in 0..4 {
            match fs::hard_link(&tmp, &lock) {
                Ok(()) => {
                    let _ = fs::remove_file(&tmp);
                    return Ok(Self { path: lock });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    match UnixStream::connect(&socket) {
                        Ok(_) => {
                            let _ = fs::remove_file(&tmp);
                            anyhow::bail!(
                                "already serving {} (socket {})",
                                project_path.display(),
                                socket.display()
                            );
                        }
                        Err(e)
                            if matches!(
                                e.kind(),
                                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                            ) =>
                        {
                            let Some((pid, owner)) = read_owner(&lock) else {
                                // Present but not yet readable: a starter is
                                // mid-write (or a foreign writer). Never unlink
                                // what may be a live owner.
                                let _ = fs::remove_file(&tmp);
                                anyhow::bail!(
                                    "the session lock for {} is being written by another process",
                                    project_path.display()
                                );
                            };
                            if pid_alive(pid) {
                                let _ = fs::remove_file(&tmp);
                                anyhow::bail!("{}", owner.live_message(project_path, pid));
                            }
                            // Re-read before unlink so a lock re-created
                            // between the check and removal is not the one we
                            // discard.
                            let unchanged = read_owner(&lock) == Some((pid, owner));
                            if unchanged {
                                let _ = fs::remove_file(&lock);
                            }
                        }
                        Err(e) => {
                            let _ = fs::remove_file(&tmp);
                            return Err(e).context("check the project socket");
                        }
                    }
                }
                Err(e) => {
                    let _ = fs::remove_file(&tmp);
                    return Err(e).context("create the session lock");
                }
            }
        }
        let _ = fs::remove_file(&tmp);
        anyhow::bail!(
            "could not acquire the session lock for {} ({})",
            project_path.display(),
            lock.display()
        )
    }
}

impl Drop for SessionLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// The PID and owner of an existing lock. A partial/unreadable file is `None`
/// and therefore stale, matching the old serve behavior.
fn read_owner(path: &Path) -> Option<(u32, Owner)> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut lines = text.lines();
    let pid = lines.next()?.trim().parse().ok()?;
    Some((pid, Owner::parse(lines.next().unwrap_or(""))))
}

fn pid_alive(pid: u32) -> bool {
    // `kill -0 4294967295` wraps to the signed `-1` on Linux, which checks
    // every process and reports success. A real PID never exceeds i32::MAX.
    if pid == 0 || pid > i32::MAX as u32 {
        return false;
    }
    std::process::Command::new("kill")
        .arg("-0")
        .arg(pid.to_string())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("p.json");
        nle_core::Project::new().save(&path).expect("save");
        (dir, path)
    }

    #[test]
    fn acquire_writes_the_pid_and_owner_and_drop_removes_it() {
        let (_dir, path) = project();
        let lock = session_lock_path(&path);
        let guard = SessionLock::acquire(&path, Owner::Tui).expect("acquire");
        let text = std::fs::read_to_string(&lock).expect("lock exists");
        let mut lines = text.lines();
        let pid: u32 = lines.next().expect("pid line").parse().expect("pid");
        assert_eq!(pid, std::process::id());
        assert_eq!(lines.next(), Some("tui"));
        drop(guard);
        assert!(!lock.exists(), "drop removes the lock");
    }

    #[test]
    fn a_second_tui_refuses_and_names_the_live_owner() {
        let (_dir, path) = project();
        let _held = SessionLock::acquire(&path, Owner::Tui).expect("first lock");
        let error = SessionLock::acquire(&path, Owner::Tui).expect_err("second must refuse");
        let text = error.to_string();
        assert!(text.contains("a TUI is already editing"), "{text}");
        assert!(text.contains(&std::process::id().to_string()), "{text}");
    }

    #[test]
    fn a_serve_owner_refuses_a_tui_during_startup() {
        let (_dir, path) = project();
        let _held = SessionLock::acquire(&path, Owner::Serve).expect("first lock");
        let error = SessionLock::acquire(&path, Owner::Tui).expect_err("tui must refuse");
        assert!(error.to_string().contains("serving is starting"), "{error}");
    }

    #[test]
    fn a_tui_owner_refuses_a_server() {
        let (_dir, path) = project();
        let _held = SessionLock::acquire(&path, Owner::Tui).expect("first lock");
        let error = SessionLock::acquire(&path, Owner::Serve).expect_err("server must refuse");
        assert!(
            error.to_string().contains("a TUI is already editing"),
            "{error}"
        );
    }

    #[test]
    fn an_mcp_owner_refuses_a_tui_and_a_server() {
        let (_dir, path) = project();
        let _held = SessionLock::acquire(&path, Owner::Mcp).expect("mcp lock");
        for owner in [Owner::Tui, Owner::Serve] {
            let error = SessionLock::acquire(&path, owner).expect_err("must refuse");
            assert!(
                error
                    .to_string()
                    .contains("an MCP session is already editing"),
                "{error}"
            );
        }
        assert_eq!(
            read_owner(&session_lock_path(&path)).expect("fresh lock").1,
            Owner::Mcp
        );
    }

    #[test]
    fn a_dead_owner_is_a_stale_lock() {
        let (_dir, path) = project();
        let lock = session_lock_path(&path);
        std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
        // Unlikely to be a live PID and outside the script's accepted range.
        std::fs::write(&lock, format!("{}\ntui\n", u32::MAX)).unwrap();
        let guard = SessionLock::acquire(&path, Owner::Tui).expect("stale lock is replaced");
        assert_eq!(read_owner(&lock).expect("fresh lock").1, Owner::Tui);
        drop(guard);
    }

    #[test]
    fn a_panic_unwinds_through_the_guard_and_removes_the_lock() {
        let (_dir, path) = project();
        let lock = session_lock_path(&path);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = SessionLock::acquire(&path, Owner::Tui).expect("acquire");
            panic!("boom");
        }));
        assert!(result.is_err(), "the panic propagated");
        assert!(!lock.exists(), "the guard's Drop ran on unwind");
    }

    #[test]
    fn an_old_pid_only_lock_is_read_as_serve() {
        let (_dir, path) = project();
        let lock = session_lock_path(&path);
        std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
        std::fs::write(&lock, format!("{}\n", std::process::id())).unwrap();
        assert_eq!(read_owner(&lock), Some((std::process::id(), Owner::Serve)));
    }
    #[test]
    fn an_empty_lock_is_a_starting_owner_not_stale() {
        let (_dir, path) = project();
        let lock = session_lock_path(&path);
        std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
        std::fs::File::create(&lock).unwrap(); // empty, as a mid-write create leaves it
        let error = SessionLock::acquire(&path, Owner::Tui).expect_err("an empty lock refuses");
        assert!(error.to_string().contains("being written"), "{error}");
        assert!(lock.exists(), "a starting owner's lock is not unlinked");
    }
}
