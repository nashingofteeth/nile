//! The application session: a document, its yank register, and its files.
//!
//! A session is either **direct** — a `Document` plus the sidecars — or
//! **remote** — a protocol client with a cached project when `nile serve`
//! owns the project socket. The TUI uses [`Session::open`] to pick; the CLI
//! and tests use [`Session::load`] for the file-backed path.
//!
//! The media-frame playhead policy lives in [`playhead`] and is shared by the
//! TUI and `nile serve`.

pub mod playhead;

mod edit;
mod intent;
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

use nle_core::edit::{Actor, EditError, Histories, History};
use nle_core::{Document, Project, ProjectError, Register, load_register, register_path};
use nle_protocol::ClientError;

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
}

impl From<ClientError> for SessionError {
    fn from(error: ClientError) -> Self {
        Self::Remote(error.to_string())
    }
}

enum Backend {
    Direct {
        document: Document,
        register: Option<Register>,
    },
    Remote(RemoteSession),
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

/// A loaded project plus the state that travels with it across commands.
pub struct Session {
    backend: Backend,
    path: PathBuf,
    /// The register sidecar as we last read/wrote it; a different stamp is a
    /// file writer's yank and must not be clobbered by our next save.
    register_stamp: Option<FileStamp>,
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
    #[allow(dead_code)] // TUI startup
    pub fn open(path: &Path) -> Result<Self, SessionError> {
        match RemoteSession::connect(path) {
            Ok(Some(remote)) => Ok(Self {
                backend: Backend::Remote(remote),
                path: path.to_path_buf(),
                register_stamp: None,
            }),
            Ok(None) => Self::load(path),
            Err(e) => Err(SessionError::Io(e)),
        }
    }

    /// Adopt a project and its per-sequence histories (the TUI), and read the
    /// shared register beside `path`.
    pub fn from_histories(project: Project, histories: Histories, path: PathBuf) -> Self {
        let register = load_register(&path);
        // Read the stamp *after* `load_register`, which may copy a legacy
        // sidecar into the state directory: that migration is ours, not a
        // foreign write.
        let register_stamp = file_stamp(&register_path(&path));
        Self {
            backend: Backend::Direct {
                document: Document::with_histories(project, histories),
                register,
            },
            path,
            register_stamp,
        }
    }

    /// A read-only command's session: load the project and current sidecars
    /// without the legacy copy-in, so `nile intent ls/show` never writes
    /// `.nile/`.
    pub fn load_readonly(path: &Path) -> Result<Self, SessionError> {
        let project = Project::load(path)?;
        let histories = Histories::load_current_or_empty(path)?;
        let register = nle_core::load_register_without_migration(path);
        let register_stamp = file_stamp(&register_path(path));
        Ok(Self {
            backend: Backend::Direct {
                document: Document::with_histories(project, histories),
                register,
            },
            path: path.to_path_buf(),
            register_stamp,
        })
    }

    /// Adopt a single stack for the active sequence (tests, scratch dumps).
    #[allow(dead_code)] // TUI tests/dump
    pub fn from_history(project: Project, history: History, path: PathBuf) -> Self {
        let active = project.active_id();
        Self::from_histories(project, Histories::from_history(active, history), path)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    #[allow(dead_code)] // TUI attach
    pub fn is_remote(&self) -> bool {
        matches!(self.backend, Backend::Remote(_))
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
    #[allow(dead_code)] // the TUI history panel (feature `tui`)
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
    #[allow(dead_code)] // TUI :add
    pub fn document_mut(&mut self) -> Option<&mut Document> {
        match &mut self.backend {
            Backend::Direct { document, .. } => Some(document),
            Backend::Remote(_) => None,
        }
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
