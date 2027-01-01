//! The application session: a document, its yank register, and its files.
//!
//! A session is either **direct** — a `Document` plus the sidecars — or
//! **remote** — a protocol client with a cached project when `nile serve`
//! owns the project socket. The TUI uses [`Session::open_or_new`] to attach or
//! start fresh, while [`Session::open`] and [`Session::load`] stay strict for
//! the CLI and tests. CLI, TUI and `nile serve` edits go through this one
//! session API; whole-project rebuilds/imports and scratch dumps use the shared
//! `WriteGuard`/`save_with_guard` helpers, never a parallel edit path.
//!
//! The media-frame playhead policy lives in [`playhead`] and is shared by the
//! TUI and `nile serve`.

use nle_store::prelude::*;
pub mod playhead;

mod edit;
pub(crate) use edit::action_would_apply;
#[cfg(feature = "tui")]
pub(crate) use edit::project_after_batch;
mod intent;
#[cfg(feature = "tui")]
mod jobs;
#[cfg(unix)]
pub(crate) mod lock;
mod remote;
mod sequence;
mod state;

use remote::RemoteSession;
pub(crate) use remote::{CLIENT_READ_TIMEOUT, client_from_stream};

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[cfg(any(test, feature = "tui"))]
use nle_core::edit::History;
use nle_core::edit::{Actor, EditError, Histories};
use nle_core::{Action, Document, Project, ProjectError, Register};
use nle_protocol::ClientError;
use nle_store::{load_register_without_migration, register_path};

/// A session file or remote failure. Project-loader errors pass through
/// unchanged; sidecar/register problems are I/O; protocol failures are
/// `Remote`.
#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error(transparent)]
    Project(#[from] ProjectError),
    #[error(transparent)]
    Edit(#[from] EditError),
    #[error(transparent)]
    Intent(#[from] nle_core::IntentError),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("protocol: {0}")]
    Remote(String),
    #[error(transparent)]
    Rpc(#[from] nle_protocol::RpcError),
    #[error("{0} changed on disk since it was loaded; retry the command")]
    Stale(String),
}

impl From<ClientError> for SessionError {
    fn from(error: ClientError) -> Self {
        match error {
            ClientError::Server(rpc) => Self::Rpc(rpc),
            other => Self::Remote(other.to_string()),
        }
    }
}

enum Backend {
    Direct {
        document: Document,
        register: Option<Register>,
    },
    Remote(RemoteSession),
}

/// A direct document's project and undo stacks, cloned so a multi-step
/// command can restore exactly what it saw before a refused or failed write.
/// Restoring replaces both together, so project/history drift is impossible.
#[derive(Clone)]
pub(crate) struct DocumentSnapshot {
    project: Project,
    histories: Histories,
}

/// A session file's identity as last read or written. Atomic saves rename a
/// fresh temp into place, so the inode changes even when the filesystem's
/// mtime granularity is coarser than the write. Mirrors the TUI's `Seen` so a
/// file writer cannot be mistaken for our own save.
#[derive(Debug, Clone, Copy, PartialEq)]
struct FileStamp {
    mtime: Option<SystemTime>,
    len: u64,
    ino: u64,
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    let ino = {
        use std::os::unix::fs::MetadataExt;
        meta.ino()
    };
    #[cfg(not(unix))]
    let ino = 0;
    Some(FileStamp {
        mtime: meta.modified().ok(),
        len: meta.len(),
        ino,
    })
}

/// A file baseline for a raw `Document` write path. The `Session` saves keep
/// their own stamps; commands that build a `Document` directly capture this
/// before loading and check it before the first write, so a save that landed
/// in between is a refusal rather than a silent overwrite.
#[derive(Debug, Clone, Copy)]
pub struct WriteGuard {
    project: Option<FileStamp>,
    history: Option<FileStamp>,
    legacy_history: Option<FileStamp>,
}

impl WriteGuard {
    pub fn capture(path: &Path) -> Self {
        Self {
            project: file_stamp(path),
            history: file_stamp(&Histories::sidecar_path(path)),
            legacy_history: file_stamp(&nle_store::state::legacy_history_path(path)),
        }
    }

    /// Refuse when either shared file (including the legacy adjacent history
    /// sidecar) moved since [`Self::capture`]. A missing project is a change
    /// too when one existed at capture, so a mutation cannot silently recreate
    /// a deleted file; a project created from nothing still captures and
    /// saves `None`.
    pub fn check(&self, path: &Path) -> Result<(), SessionError> {
        let project = file_stamp(path);
        if project != self.project {
            return Err(SessionError::Stale(path.display().to_string()));
        }
        let sidecar = Histories::sidecar_path(path);
        if file_stamp(&sidecar) != self.history {
            return Err(SessionError::Stale(sidecar.display().to_string()));
        }
        let legacy = nle_store::state::legacy_history_path(path);
        if file_stamp(&legacy) != self.legacy_history {
            return Err(SessionError::Stale(legacy.display().to_string()));
        }
        Ok(())
    }
}

/// Whether an action writes the shared yank register. Register-only edits
/// must still restamp the file when the value is unchanged, so a live server
/// sees a one-shot CLI yank took ownership.
pub(crate) fn action_touches_register(action: &Action) -> bool {
    matches!(action, Action::Yank { .. } | Action::YankRange { .. })
}

/// Check the guard, then save the project. The raw-path counterpart of
/// `Session::save_project`: when an undo sidecar exists, clamp and persist it
/// alongside the project (loading it first if the caller started with an
/// empty document history); without one, leave the save project-only.
pub fn save_with_guard(
    doc: &mut Document,
    path: &Path,
    guard: &mut WriteGuard,
) -> Result<(), SessionError> {
    guard.check(path)?;
    if guard.history.is_some() || guard.legacy_history.is_some() {
        let empty = doc
            .histories()
            .state()
            .stacks
            .values()
            .all(|stack| stack.done.is_empty() && stack.undone.is_empty());
        if empty {
            let histories = Histories::load_project_or_empty(path)?;
            doc.set_histories(histories);
        }
        return save_project_and_history_with_guard(doc, path, guard);
    }
    doc.save(path)?;
    // Our own project save must not read as foreign to a later sidecar save.
    guard.project = file_stamp(path);
    Ok(())
}

/// Save the project and its undo sidecar as one guarded pair for raw CLI
/// documents: check both stamps before writing either, then restore the old
/// project bytes if the sidecar write or its guard refuses.
pub fn save_project_and_history_with_guard(
    doc: &mut Document,
    path: &Path,
    guard: &mut WriteGuard,
) -> Result<(), SessionError> {
    guard.check(path)?;
    let before = state::snapshot_project(path)?;
    doc.save(path)?;
    let saved_project = file_stamp(path);
    guard.project = saved_project;
    let history_result = (|| -> Result<(), SessionError> {
        guard.check(path)?;
        doc.save_history(path)?;
        Ok(())
    })();
    match history_result {
        Ok(()) => {
            guard.history = file_stamp(&Histories::sidecar_path(path));
            guard.legacy_history = file_stamp(&nle_store::state::legacy_history_path(path));
            Ok(())
        }
        Err(error) => {
            let restored = restore_project_if_unchanged(path, saved_project, &before);
            guard.project = file_stamp(path);
            guard.history = file_stamp(&Histories::sidecar_path(path));
            guard.legacy_history = file_stamp(&nle_store::state::legacy_history_path(path));
            match restored {
                Ok(()) => Err(error),
                Err(rollback) => Err(SessionError::Io(std::io::Error::other(format!(
                    "{error}; restoring project {} failed: {rollback}",
                    path.display()
                )))),
            }
        }
    }
}

/// Restore pre-command project bytes only while the file still has the stamp
/// our own save produced; a foreign writer's newer file must survive rollback.
fn restore_project_if_unchanged(
    path: &Path,
    saved: Option<FileStamp>,
    before: &state::ProjectSnapshot,
) -> std::io::Result<()> {
    if file_stamp(path) == saved {
        state::restore_project(path, before)?;
    }
    Ok(())
}

/// A loaded project plus the state that travels with it across commands.
pub struct Session {
    backend: Backend,
    path: PathBuf,
    /// The project file and its undo sidecar as we last read/wrote them; a
    /// different stamp is a foreign writer. The server reloads before serving
    /// a call, so a stale apply conflicts instead of overwriting the edit.
    project_stamp: Option<FileStamp>,
    history_stamp: Option<FileStamp>,
    /// The legacy adjacent history sidecar stamp too: a load may read it
    /// without migrating, so a foreign edit or creation there is stale too.
    legacy_history_stamp: Option<FileStamp>,
    /// The register sidecar as we last read/wrote it; a different stamp is a
    /// file writer's yank and must not be clobbered by our next save.
    register_stamp: Option<FileStamp>,
    /// The register value as last read/wrote, so `save_if` writes the
    /// register only when an action actually changed it (a project/history
    /// save must not restamp or steal a live connection's register).
    register_saved: Option<Register>,
    /// An action in this session wrote the register (even to the same
    /// value), so the next save must restamp the sidecar.
    register_touched: bool,
    /// The direct document's project and stacks as last loaded or saved.
    /// Failed saves restore this pair so a rolled-back disk write never leaves
    /// a mutated in-memory project/history behind.
    baseline: Option<DocumentSnapshot>,
    /// Test-only count of paired project/history save attempts.
    #[cfg(test)]
    pub(crate) save_pairs: usize,
}

impl Session {
    /// Load the file-backed project, its history sidecar and register.
    pub fn load(path: &Path) -> Result<Self, SessionError> {
        let project = Project::load(path)?;
        let histories = Histories::load_project_or_empty(path)?;
        Ok(Self::from_histories(project, histories, path.to_path_buf()))
    }

    /// Open the live server when its socket accepts; otherwise load the file.
    /// A non-connection error (permissions, broken protocol) is reported
    /// rather than silently falling back to a second writer.
    pub fn open(path: &Path) -> Result<Self, SessionError> {
        Self::open_with(path, false)
    }

    /// Open for the TUI: attach to a live server, else load the file, else
    /// start an empty project in memory whose first save creates `path`.
    /// Only a missing file falls back; a corrupt, wrong-version or refused
    /// project still fails rather than being replaced.
    #[cfg(any(test, feature = "tui"))]
    pub fn open_or_new(path: &Path) -> Result<Self, SessionError> {
        match RemoteSession::connect(path) {
            Ok(Some(remote)) => Ok(Self {
                backend: Backend::Remote(remote),
                path: path.to_path_buf(),
                project_stamp: None,
                history_stamp: None,
                legacy_history_stamp: None,
                register_stamp: None,
                register_saved: None,
                register_touched: false,
                baseline: None,
                #[cfg(test)]
                save_pairs: 0,
            }),
            Ok(None) => match Self::load(path) {
                Ok(session) => Ok(session),
                Err(SessionError::Project(ProjectError::NotFound(_))) => Ok(Self::from_histories(
                    Project::new(),
                    Histories::default(),
                    path.to_path_buf(),
                )),
                Err(error) => Err(error),
            },
            Err(e) => Err(SessionError::Io(e)),
        }
    }

    /// Open like [`Session::open`], but a direct load never runs the legacy
    /// history copy-in: preview and other reads must not create `.nile/`.
    pub fn open_readonly(path: &Path) -> Result<Self, SessionError> {
        Self::open_with(path, true)
    }

    fn open_with(path: &Path, readonly: bool) -> Result<Self, SessionError> {
        match RemoteSession::connect(path) {
            Ok(Some(remote)) => Ok(Self {
                backend: Backend::Remote(remote),
                path: path.to_path_buf(),
                project_stamp: None,
                history_stamp: None,
                legacy_history_stamp: None,
                register_stamp: None,
                register_saved: None,
                register_touched: false,
                baseline: None,
                #[cfg(test)]
                save_pairs: 0,
            }),
            Ok(None) if readonly => Self::load_readonly_with_legacy(path),
            Ok(None) => Self::load(path),
            Err(e) => Err(SessionError::Io(e)),
        }
    }

    /// Adopt a project and its per-sequence histories (the TUI), and read the
    /// shared register beside `path`.
    pub fn from_histories(project: Project, histories: Histories, path: PathBuf) -> Self {
        // Read a legacy register without copying it into the state directory.
        // A refused command must not mutate disk; the first register write
        // lands the migrated value atomically through `save_register`.
        let register = load_register_without_migration(&path);
        let register_saved = register.clone();
        let register_stamp = file_stamp(&register_path(&path));
        let project_stamp = file_stamp(&path);
        let history_stamp = file_stamp(&Histories::sidecar_path(&path));
        let legacy_history_stamp = file_stamp(&nle_store::state::legacy_history_path(&path));
        let mut session = Self {
            backend: Backend::Direct {
                document: Document::with_histories(project, histories),
                register,
            },
            path,
            project_stamp,
            history_stamp,
            legacy_history_stamp,
            register_stamp,
            register_saved,
            register_touched: false,
            baseline: None,
            #[cfg(test)]
            save_pairs: 0,
        };
        session.refresh_baseline();
        session
    }

    /// A read-only command's session: load the project and current sidecars
    /// without the legacy copy-in, so `nile intent ls/show` never writes
    /// `.nile/`.
    pub fn load_readonly(path: &Path) -> Result<Self, SessionError> {
        Self::load_readonly_mode(path, false)
    }

    /// Like [`Self::load_readonly`], but reads a legacy adjacent history
    /// sidecar without migrating it so preview agrees with the write path.
    fn load_readonly_with_legacy(path: &Path) -> Result<Self, SessionError> {
        Self::load_readonly_mode(path, true)
    }

    fn load_readonly_mode(path: &Path, legacy_history: bool) -> Result<Self, SessionError> {
        let project = Project::load(path)?;
        let histories = if legacy_history {
            Histories::load_without_migration(path)?
        } else {
            Histories::load_current_or_empty(path)?
        };
        let register = load_register_without_migration(path);
        let register_saved = register.clone();
        let register_stamp = file_stamp(&register_path(path));
        let mut session = Self {
            backend: Backend::Direct {
                document: Document::with_histories(project, histories),
                register,
            },
            path: path.to_path_buf(),
            project_stamp: file_stamp(path),
            history_stamp: file_stamp(&Histories::sidecar_path(path)),
            legacy_history_stamp: file_stamp(&nle_store::state::legacy_history_path(path)),
            register_stamp,
            register_saved,
            register_touched: false,
            baseline: None,
            #[cfg(test)]
            save_pairs: 0,
        };
        session.refresh_baseline();
        Ok(session)
    }

    /// Whether a foreign writer replaced the project or its undo sidecar, or
    /// removed the project. A read keeps the in-memory snapshot when reload
    /// cannot adopt the file; a mutation refuses instead of recreating it. A
    /// remote session leaves both files to the server.
    pub fn changed_on_disk(&self) -> bool {
        if self.is_remote() {
            return false;
        }
        file_stamp(&self.path) != self.project_stamp
            || file_stamp(&Histories::sidecar_path(&self.path)) != self.history_stamp
            || file_stamp(&nle_store::state::legacy_history_path(&self.path))
                != self.legacy_history_stamp
    }

    /// A save may only write a project it loaded (or a genuinely new project
    /// it started in memory). A different stamp — including a deleted file —
    /// is a foreign save that must win; the CLI reports it instead of
    /// overwriting.
    fn ensure_project_current(&self) -> Result<(), SessionError> {
        if self.is_remote() {
            return Ok(());
        }
        let now = file_stamp(&self.path);
        if now != self.project_stamp {
            Err(SessionError::Stale(self.path.display().to_string()))
        } else {
            Ok(())
        }
    }

    /// The sidecar save also requires the project it describes to be ours.
    fn ensure_history_current(&self) -> Result<(), SessionError> {
        self.ensure_project_current()?;
        if self.is_remote() {
            return Ok(());
        }
        let sidecar = Histories::sidecar_path(&self.path);
        if file_stamp(&sidecar) != self.history_stamp {
            return Err(SessionError::Stale(sidecar.display().to_string()));
        }
        let legacy = nle_store::state::legacy_history_path(&self.path);
        if file_stamp(&legacy) != self.legacy_history_stamp {
            return Err(SessionError::Stale(legacy.display().to_string()));
        }
        Ok(())
    }

    /// Adopt the project, sidecars and register now on disk when a foreign
    /// writer changed them. Returns whether anything was adopted.
    ///
    /// The server calls this before every call: a one-shot CLI edit beside
    /// `nile serve` used to be invisible, and the server's next apply would
    /// overwrite it. Reloading makes the stale `base_revision` fail CAS
    /// instead. The actor survives, so a reloaded session still records
    /// `nile-serve`.
    pub fn reload(&mut self) -> Result<bool, SessionError> {
        if self.is_remote() || !self.changed_on_disk() {
            return Ok(false);
        }
        let actor = match &self.backend {
            Backend::Direct { document, .. } => document.actor().clone(),
            Backend::Remote(_) => return Ok(false),
        };
        let project = Project::load(&self.path)?;
        let histories = Histories::load_project_or_empty(&self.path)?;
        let register = load_register_without_migration(&self.path);
        let register_saved = register.clone();
        let project_stamp = file_stamp(&self.path);
        let history_stamp = file_stamp(&Histories::sidecar_path(&self.path));
        let legacy_history_stamp = file_stamp(&nle_store::state::legacy_history_path(&self.path));
        let register_stamp = file_stamp(&register_path(&self.path));
        let mut document = Document::with_histories(project, histories);
        document.set_actor(actor);
        self.backend = Backend::Direct { document, register };
        self.project_stamp = project_stamp;
        self.history_stamp = history_stamp;
        self.legacy_history_stamp = legacy_history_stamp;
        self.register_stamp = register_stamp;
        self.register_saved = register_saved;
        self.register_touched = false;
        self.refresh_baseline();
        Ok(true)
    }

    /// Adopt a single stack for the active sequence (tests, scratch dumps).
    #[cfg(any(test, feature = "tui"))]
    pub fn from_history(project: Project, history: History, path: PathBuf) -> Self {
        let active = project.active_id();
        Self::from_histories(project, Histories::from_history(active, history), path)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_remote(&self) -> bool {
        matches!(self.backend, Backend::Remote(_))
    }

    /// Whether a register is loaded (from the project or a file writer).
    /// The server marks a persisted register as foreign-owned so no
    /// connection may paste it before it yanks.
    pub fn has_register(&self) -> bool {
        match &self.backend {
            Backend::Direct { register, .. } => register.is_some(),
            Backend::Remote(_) => false,
        }
    }

    pub fn project(&self) -> &Project {
        match &self.backend {
            Backend::Direct { document, .. } => document.project(),
            Backend::Remote(remote) => &remote.project,
        }
    }

    pub fn revision(&self) -> u64 {
        match &self.backend {
            Backend::Direct { document, .. } => document.revision(),
            Backend::Remote(remote) => remote.revision,
        }
    }

    pub fn depth(&self) -> usize {
        match &self.backend {
            Backend::Direct { document, .. } => document.depth(),
            Backend::Remote(remote) => remote.depth as usize,
        }
    }

    /// The direct document's per-sequence stacks. `None` for a remote
    /// session: the server owns the live stacks, and a cached project has
    /// none to expose.
    pub fn histories(&self) -> Option<&Histories> {
        match &self.backend {
            Backend::Direct { document, .. } => Some(document.histories()),
            Backend::Remote(_) => None,
        }
    }

    /// The active sequence's undo stack, when this session owns the file.
    /// `None` makes "remote has no local history" a type, not a runtime
    /// convention: callers cannot mistake an empty stack for a live one.
    #[cfg(feature = "tui")]
    pub fn history(&self) -> Option<&History> {
        self.histories()?.get(self.project().active_id())
    }

    pub fn set_actor(&mut self, actor: Actor) {
        if let Backend::Direct { document, .. } = &mut self.backend {
            document.set_actor(actor);
        }
    }

    /// The direct document, for process-bound commands (`:add` probes a file
    /// and records the pool insertion). Remote sessions do not expose one.
    #[cfg(feature = "tui")]
    pub fn document_mut(&mut self) -> Option<&mut Document> {
        match &mut self.backend {
            Backend::Direct { document, .. } => Some(document),
            Backend::Remote(_) => None,
        }
    }

    /// Clone the direct document's project and stacks for rollback around a
    /// fallible multi-step command. Remote sessions own no local snapshot.
    #[cfg(feature = "tui")]
    pub(crate) fn snapshot_document(&self) -> Option<DocumentSnapshot> {
        match &self.backend {
            Backend::Direct { document, .. } => Some(DocumentSnapshot {
                project: document.project().clone(),
                histories: document.histories().clone(),
            }),
            Backend::Remote(_) => None,
        }
    }

    /// Restore a snapshot taken by [`Self::snapshot_document`].
    #[cfg(feature = "tui")]
    pub(crate) fn restore_document(&mut self, snapshot: DocumentSnapshot) {
        if let Backend::Direct { document, .. } = &mut self.backend {
            *document = Document::with_histories(snapshot.project, snapshot.histories);
        }
        self.refresh_baseline();
    }
}

impl Deref for Session {
    type Target = Project;

    fn deref(&self) -> &Project {
        self.project()
    }
}

#[cfg(test)]
mod tests;
