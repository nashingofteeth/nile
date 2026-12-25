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
//! always has — one PID policy, not one per front-end. A hard link places the
//! lock atomically; exFAT/FAT/SMB, which cannot hard-link, fall back to an
//! exclusive create (`place_lock`).

use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use nle_store::state::{session_lock_path, session_socket_path, state_dir};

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
            Self::Serve => format!(
                "a server is already editing {} (pid {pid}); quit it before starting another session",
                project.display()
            ),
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

/// The held lock, removed when this value drops — but only while the file
/// still names this process, so a stale-takeover or a second session's lock
/// is never unlinked by the first owner's exit.
#[derive(Debug)]
pub(crate) struct SessionLock {
    path: PathBuf,
    pid: u32,
    owner: Owner,
}

impl SessionLock {
    /// Serialize startup before touching the socket path. The lock's PID lets
    /// a later starter distinguish a live/starting owner from a crash
    /// leftover.
    pub(crate) fn acquire(project_path: &Path, owner: Owner) -> Result<Self> {
        Self::acquire_with(project_path, owner, |from, to| std::fs::hard_link(from, to))
    }

    /// [`Self::acquire`] with the link operation injected. Hard links are the
    /// default because they never expose an empty lock; a filesystem that
    /// cannot provide them (exFAT/FAT/SMB) falls back to an exclusive create.
    fn acquire_with(
        project_path: &Path,
        owner: Owner,
        link: impl Fn(&Path, &Path) -> io::Result<()>,
    ) -> Result<Self> {
        use std::os::unix::net::UnixStream;

        let socket = session_socket_path(project_path);
        let lock = session_lock_path(project_path);
        let dir = state_dir(project_path);
        private_dir(&dir).context("create the project state directory")?;
        let pid = std::process::id();

        // The staging file is removed on every exit, including errors.
        let tmp = TempOwner(dir.join(format!(".serve.lock.{pid}.tmp")));
        for _ in 0..4 {
            match place_lock(&tmp.0, &lock, pid, owner, &link) {
                Ok(Placement::Placed) => {
                    return Ok(Self {
                        path: lock,
                        pid,
                        owner,
                    });
                }
                Ok(Placement::Exists) => match UnixStream::connect(&socket) {
                    Ok(_) => anyhow::bail!(
                        "already serving {} (socket {})",
                        project_path.display(),
                        socket.display()
                    ),
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::NotFound
                                | io::ErrorKind::ConnectionRefused
                                // A path longer than `sun_path` cannot name a
                                // live socket (macOS's limit is shorter than
                                // Linux's); let the lock decide instead.
                                | io::ErrorKind::InvalidInput
                        ) =>
                    {
                        let Some((owner_pid, existing)) = read_owner(&lock) else {
                            // Present but not yet readable: a starter is
                            // mid-write (or a foreign writer). Never unlink
                            // what may be a live owner.
                            anyhow::bail!(
                                "the session lock for {} is being written by another process",
                                project_path.display()
                            );
                        };
                        if pid_alive(owner_pid) {
                            anyhow::bail!("{}", existing.live_message(project_path, owner_pid));
                        }
                        // Re-read before unlink so a lock re-created between
                        // the check and removal is not the one we discard.
                        if read_owner(&lock) == Some((owner_pid, existing)) {
                            let _ = std::fs::remove_file(&lock);
                        }
                    }
                    Err(e) => return Err(e).context("check the project socket"),
                },
                Err(e) => return Err(e).context("create the session lock"),
            }
        }
        anyhow::bail!(
            "could not acquire the session lock for {} ({})",
            project_path.display(),
            lock.display()
        )
    }
}

/// Whether the link operation reached the lock path.
enum Placement {
    Placed,
    Exists,
}

/// Remove the staging file however placement ends, including errors.
struct TempOwner(PathBuf);

impl Drop for TempOwner {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn write_owner(file: &mut std::fs::File, pid: u32, owner: Owner) -> io::Result<()> {
    use std::io::Write as _;
    writeln!(file, "{pid}")?;
    writeln!(file, "{}", owner.name())?;
    file.flush()
}

fn write_owner_file(path: &Path, pid: u32, owner: Owner) -> io::Result<()> {
    let mut file = std::fs::File::create(path)?;
    write_owner(&mut file, pid, owner)
}

/// exFAT/FAT/SMB cannot hard-link (ENOTSUP); some mounts report EPERM instead.
/// Either way, fall back to an exclusive create and an in-place write.
fn link_unsupported(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::Unsupported | io::ErrorKind::PermissionDenied
    )
}

/// Put a complete owner file at `lock`. The hard link keeps the lock from ever
/// being visible empty; the fallback's short empty window is covered by the
/// caller's "being written" refusal.
fn place_lock(
    tmp: &Path,
    lock: &Path,
    pid: u32,
    owner: Owner,
    link: &impl Fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<Placement> {
    write_owner_file(tmp, pid, owner)?;
    match link(tmp, lock) {
        Ok(()) => Ok(Placement::Placed),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(Placement::Exists),
        Err(e) if link_unsupported(&e) => {
            let mut file = match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(lock)
            {
                Ok(file) => file,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    return Ok(Placement::Exists);
                }
                Err(e) => return Err(e),
            };
            if let Err(e) = write_owner(&mut file, pid, owner) {
                // We created this lock, so a partial write is ours to clear;
                // leaving it would block every later starter as "starting".
                let _ = std::fs::remove_file(lock);
                return Err(e);
            }
            Ok(Placement::Placed)
        }
        Err(e) => Err(e),
    }
}

impl Drop for SessionLock {
    fn drop(&mut self) {
        // Another process may have replaced the lock after ours went stale
        // (or a second session in this one owns it now): removing blindly
        // would open the singleton gate.
        if read_owner(&self.path) == Some((self.pid, self.owner)) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// The state directory holds history, clipboard and analysis; keep it private
/// even when a permissive umask created it.
fn private_dir(dir: &Path) -> io::Result<()> {
    nle_store::state::create_private_dir(dir)
}

/// The PID and owner of a readable existing lock. A partial/unreadable file is
/// `None`; `acquire_with` treats that as a starting/foreign owner and refuses
/// instead of clearing it.
fn read_owner(path: &Path) -> Option<(u32, Owner)> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut lines = text.lines();
    let pid = lines.next()?.trim().parse().ok()?;
    Some((pid, Owner::parse(lines.next().unwrap_or(""))))
}

fn pid_alive(pid: u32) -> bool {
    // A real PID never exceeds i32::MAX; larger values used to wrap `kill -0`
    // to -1, which checked every process and reported success.
    if pid == 0 || pid > i32::MAX as u32 {
        return false;
    }
    // `kill -0` cannot tell ESRCH ("no such process") from EPERM ("not ours")
    // or a missing `kill`: all three fail, and treating them as dead lets a
    // starter unlink a live lock it merely cannot signal. `ps -p` reports a
    // pid regardless of ownership, so only an empty result proves death.
    match std::process::Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "pid="])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .output()
    {
        Ok(out) => out.stdout.iter().any(|b| !b.is_ascii_whitespace()),
        // Cannot probe at all: never treat an unknown owner as dead.
        Err(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_store::prelude::*;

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
        assert!(
            error.to_string().contains("a server is already editing"),
            "{error}"
        );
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
    fn a_stale_lock_on_a_sun_path_too_long_is_cleared() {
        let dir = tempfile::tempdir().expect("tempdir");
        let deep = dir.path().join("x".repeat(120));
        std::fs::create_dir_all(&deep).expect("deep dir");
        let path = deep.join("p.json");
        nle_core::Project::new().save(&path).expect("save");
        let lock = session_lock_path(&path);
        std::fs::create_dir_all(lock.parent().unwrap()).expect("state dir");
        std::fs::write(&lock, format!("{}\ntui\n", u32::MAX)).expect("stale lock");
        let guard = SessionLock::acquire(&path, Owner::Tui)
            .expect("a too-long socket path is not a live server");
        assert_eq!(read_owner(&lock).expect("fresh lock").1, Owner::Tui);
        drop(guard);
    }

    #[test]
    fn drop_does_not_remove_a_lock_it_no_longer_owns() {
        let (_dir, path) = project();
        let lock = session_lock_path(&path);
        let guard = SessionLock::acquire(&path, Owner::Tui).expect("acquire");
        // Another owner replaced the file (a stale takeover or a second
        // session); our Drop must leave it alone.
        std::fs::write(&lock, "1\nserve\n").expect("replace the lock");
        drop(guard);
        assert_eq!(read_owner(&lock), Some((1, Owner::Serve)));
        assert!(lock.exists(), "the replacement lock survives");
    }

    #[cfg(unix)]
    #[test]
    fn the_state_directory_is_private_even_under_a_permissive_umask() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, path) = project();
        let state = nle_store::state::state_dir(&path);
        std::fs::create_dir_all(&state).unwrap();
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o755)).unwrap();
        let _guard = SessionLock::acquire(&path, Owner::Tui).expect("acquire");
        let mode = std::fs::metadata(&state).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "history and clipboard are owner-only");
    }

    #[test]
    fn an_unsignalable_live_pid_is_alive() {
        // pid 1 is live but generally not ours to signal; `kill -0` would
        // report failure and a stale-lock path would steal it.
        assert!(pid_alive(1), "pid 1 must not be mistaken for a dead owner");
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

    fn no_link(kind: io::ErrorKind) -> impl Fn(&Path, &Path) -> io::Result<()> {
        move |_, _| Err(io::Error::from(kind))
    }

    #[test]
    fn a_filesystem_without_hard_links_falls_back_to_exclusive_create() {
        for kind in [io::ErrorKind::Unsupported, io::ErrorKind::PermissionDenied] {
            let (_dir, path) = project();
            let lock = session_lock_path(&path);
            let guard = SessionLock::acquire_with(&path, Owner::Tui, no_link(kind))
                .unwrap_or_else(|e| panic!("{kind:?} must fall back: {e}"));
            assert_eq!(
                read_owner(&lock),
                Some((std::process::id(), Owner::Tui)),
                "{kind:?}: the fallback writes the PID and owner"
            );
            let leftovers: Vec<_> = std::fs::read_dir(lock.parent().unwrap())
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|name| name.contains(".tmp"))
                .collect();
            assert!(
                leftovers.is_empty(),
                "{kind:?}: temp left behind: {leftovers:?}"
            );
            drop(guard);
            assert!(!lock.exists(), "{kind:?}: drop removes the lock");
        }
    }

    #[test]
    fn the_hard_link_fallback_refuses_a_live_owner() {
        let (_dir, path) = project();
        let _held =
            SessionLock::acquire_with(&path, Owner::Tui, no_link(io::ErrorKind::Unsupported))
                .expect("first fallback lock");
        let error =
            SessionLock::acquire_with(&path, Owner::Tui, no_link(io::ErrorKind::Unsupported))
                .expect_err("a live owner must refuse");
        assert!(
            error.to_string().contains("a TUI is already editing"),
            "{error}"
        );
    }

    #[test]
    fn the_hard_link_fallback_replaces_a_dead_owner() {
        let (_dir, path) = project();
        let lock = session_lock_path(&path);
        std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
        std::fs::write(&lock, format!("{}\ntui\n", u32::MAX)).unwrap();
        let guard =
            SessionLock::acquire_with(&path, Owner::Tui, no_link(io::ErrorKind::Unsupported))
                .expect("a dead owner is replaced");
        assert_eq!(read_owner(&lock), Some((std::process::id(), Owner::Tui)));
        drop(guard);
    }

    #[test]
    fn a_failed_link_removes_the_temp_file() {
        let (_dir, path) = project();
        let lock = session_lock_path(&path);
        let error = SessionLock::acquire_with(&path, Owner::Tui, |_, _| {
            Err(io::Error::from(io::ErrorKind::Other))
        })
        .expect_err("an unhandled link error must fail");
        assert!(
            error.to_string().contains("create the session lock"),
            "{error}"
        );
        assert!(!lock.exists(), "no lock was placed");
        let leftovers: Vec<_> = std::fs::read_dir(lock.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "temp left behind: {leftovers:?}");
    }
}
