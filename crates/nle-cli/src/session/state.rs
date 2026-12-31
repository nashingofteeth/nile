use nle_store::prelude::*;
use std::path::Path;
#[cfg(any(test, feature = "tui"))]
use std::time::{Duration, Instant};

use nle_core::edit::Histories;
use nle_core::{Register, grid_time, secs_f64};
use nle_store::{load_register_without_migration, register_path, save_register};

use super::{Backend, DocumentSnapshot, Session, SessionError, file_stamp};

/// The project file bytes and mtime before a paired save, so a failed history
/// write can restore the project in place (keeping the same inode/stamp).
pub(super) struct ProjectSnapshot {
    existed: bool,
    bytes: Vec<u8>,
    modified: Option<std::time::SystemTime>,
}

pub(super) fn snapshot_project(path: &Path) -> std::io::Result<ProjectSnapshot> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(ProjectSnapshot {
            existed: true,
            bytes,
            modified: std::fs::metadata(path).ok().and_then(|m| m.modified().ok()),
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(ProjectSnapshot {
            existed: false,
            bytes: Vec::new(),
            modified: None,
        }),
        Err(error) => Err(error),
    }
}

pub(super) fn restore_project(path: &Path, snapshot: &ProjectSnapshot) -> std::io::Result<()> {
    if !snapshot.existed {
        return match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        };
    }
    std::fs::write(path, &snapshot.bytes)?;
    if let Some(modified) = snapshot.modified
        && let Ok(file) = std::fs::OpenOptions::new().write(true).open(path)
    {
        let _ = file.set_times(std::fs::FileTimes::new().set_modified(modified));
    }
    Ok(())
}

impl Session {
    pub fn set_playhead(&mut self, at: f64) -> f64 {
        match &mut self.backend {
            Backend::Direct { document, .. } => document.set_playhead(at),
            Backend::Remote(remote) => {
                let snapped = grid_time(remote.project.fps.as_ref(), at);
                match remote.call(|client| client.set_playhead(snapped)) {
                    Ok(reply) => {
                        remote.project.playhead = reply.at;
                        remote.revision = reply.revision;
                        remote.depth = reply.depth;
                        let _ = remote.client.drain_buffered_events();
                        secs_f64(&reply.at)
                    }
                    Err(error) => {
                        remote.save_error = Some(error.to_string());
                        secs_f64(&remote.project.playhead)
                    }
                }
            }
        }
    }

    #[cfg(test)]
    pub fn register(&self) -> Option<&Register> {
        match &self.backend {
            Backend::Direct { register, .. } => register.as_ref(),
            Backend::Remote(_) => None,
        }
    }

    pub fn set_register(&mut self, register: Option<Register>) {
        if let Backend::Direct {
            register: current, ..
        } = &mut self.backend
        {
            *current = register;
        }
    }

    /// Re-fetch a remote session (a manual reload or a foreign edit).
    #[cfg(feature = "tui")]
    pub fn refresh(&mut self) -> Result<bool, SessionError> {
        match &mut self.backend {
            Backend::Direct { .. } => Ok(false),
            Backend::Remote(remote) => {
                let before = remote.revision;
                remote.refresh()?;
                Ok(remote.revision != before)
            }
        }
    }

    /// Cheap remote revision poll for the TUI tick.
    #[cfg(any(test, feature = "tui"))]
    pub fn poll_remote(&mut self) -> Result<bool, SessionError> {
        match &mut self.backend {
            Backend::Direct { .. } => Ok(false),
            Backend::Remote(remote) => {
                if remote.failed.is_some() {
                    return Ok(false);
                }
                if remote.last_poll.elapsed() < Duration::from_millis(200) {
                    return Ok(false);
                }
                remote.last_poll = Instant::now();
                let hello = remote
                    .call(|client| client.hello())
                    .map_err(|e| SessionError::Remote(e.to_string()))?;
                if hello.revision == remote.revision && hello.active == remote.project.active_id() {
                    remote.depth = hello.depth;
                    let _ = remote.client.drain_buffered_events();
                    return Ok(false);
                }
                remote.project = remote
                    .call(|client| client.show())
                    .map_err(|e| SessionError::Remote(e.to_string()))?;
                remote.revision = hello.revision;
                remote.depth = hello.depth;
                let _ = remote.client.drain_buffered_events();
                Ok(true)
            }
        }
    }

    /// Save project, history, and register. This is the CLI's one-shot path.
    pub fn persist(&mut self) -> Result<(), SessionError> {
        self.save_if(true, true)
    }

    pub fn save_register(&mut self) -> std::io::Result<()> {
        match &mut self.backend {
            Backend::Direct { register, .. } => {
                let value = register.clone();
                save_register(&self.path, value.as_ref())?;
                self.register_stamp = file_stamp(&register_path(&self.path));
                self.register_saved = value;
                self.register_touched = false;
                Ok(())
            }
            Backend::Remote(remote) => match remote.take_save_error() {
                Some(reason) => Err(std::io::Error::other(reason)),
                None => Ok(()),
            },
        }
    }

    /// Remember the current direct document as the state a failed save rolls
    /// back to (remote sessions leave saves to the server).
    pub(super) fn refresh_baseline(&mut self) {
        self.baseline = match &self.backend {
            Backend::Direct { document, .. } => Some(DocumentSnapshot {
                project: document.project().clone(),
                histories: document.histories().clone(),
            }),
            Backend::Remote(_) => None,
        };
    }

    /// Restore the in-memory project/history pair from the last saved baseline,
    /// keeping the live session actor (serve/MCP set it after load).
    pub(super) fn restore_baseline_document(&mut self) {
        let Some(baseline) = self.baseline.clone() else {
            return;
        };
        let actor = match &self.backend {
            Backend::Direct { document, .. } => Some(document.actor().clone()),
            Backend::Remote(_) => None,
        };
        if let Backend::Direct { document, .. } = &mut self.backend {
            *document = nle_core::Document::with_histories(baseline.project, baseline.histories);
            if let Some(actor) = actor {
                document.set_actor(actor);
            }
        }
    }

    /// Write only the project file and re-baseline its stamp.
    fn write_project(&mut self) -> Result<(), SessionError> {
        self.ensure_project_current()?;
        match &mut self.backend {
            Backend::Direct { document, .. } => {
                document.save(&self.path)?;
                // Our own write, not a foreign one: re-baseline the stamp so
                // the next `changed_on_disk` does not reload our own save.
                self.project_stamp = file_stamp(&self.path);
                Ok(())
            }
            Backend::Remote(remote) => match remote.take_save_error() {
                Some(reason) => Err(SessionError::Remote(reason)),
                None => Ok(()),
            },
        }
    }

    /// Write only the history sidecar and re-baseline its stamp.
    fn write_history(&mut self) -> Result<(), SessionError> {
        self.ensure_history_current()?;
        match &mut self.backend {
            Backend::Direct { document, .. } => {
                document.save_history(&self.path)?;
                self.history_stamp = file_stamp(&Histories::sidecar_path(&self.path));
                Ok(())
            }
            Backend::Remote(remote) => match remote.take_save_error() {
                Some(reason) => Err(SessionError::Remote(reason)),
                None => Ok(()),
            },
        }
    }

    /// Save the project (a playhead move, a TUI reload). When an undo sidecar
    /// exists it is persisted too: `Document::save` clamps recorded snapshots
    /// in memory, and a project-only save must not leave the old sidecar on
    /// disk. With no sidecar this stays project-only and creates none. A
    /// foreign save that landed after this session loaded is refused, not
    /// overwritten; a failed write restores the last-saved in-memory baseline.
    pub fn save_project(&mut self) -> Result<(), SessionError> {
        let has_sidecar = !self.is_remote()
            && (self.history_stamp.is_some()
                || self.legacy_history_stamp.is_some()
                || file_stamp(&Histories::sidecar_path(&self.path)).is_some()
                || nle_store::state::legacy_history_path(&self.path).exists());
        if has_sidecar {
            return self.save_project_and_history();
        }
        match self.write_project() {
            Ok(()) => {
                self.refresh_baseline();
                Ok(())
            }
            Err(error) => {
                self.restore_baseline_document();
                Err(error)
            }
        }
    }

    /// Save only the undo stack beside the project. The project must still be
    /// the one this stack describes; a failed write restores the baseline.
    pub fn save_history(&mut self) -> Result<(), SessionError> {
        match self.write_history() {
            Ok(()) => {
                self.refresh_baseline();
                Ok(())
            }
            Err(error) => {
                self.restore_baseline_document();
                Err(error)
            }
        }
    }

    /// Save the project and its undo sidecar as one guarded pair: check both
    /// shared files before writing either, restore the old project bytes and
    /// stamps if the history write fails, and restore the last-saved in-memory
    /// document/histories on any failure. A stale sidecar or history I/O error
    /// therefore leaves disk and memory agreeing on the old state.
    pub fn save_project_and_history(&mut self) -> Result<(), SessionError> {
        #[cfg(test)]
        {
            self.save_pairs += 1;
        }
        if let Backend::Remote(remote) = &mut self.backend {
            return match remote.take_save_error() {
                Some(reason) => Err(SessionError::Remote(reason)),
                None => Ok(()),
            };
        }
        if let Err(error) = self.ensure_history_current() {
            self.restore_baseline_document();
            return Err(error);
        }
        let before = match snapshot_project(&self.path) {
            Ok(before) => before,
            Err(error) => {
                self.restore_baseline_document();
                return Err(error.into());
            }
        };
        let stamps = (
            self.project_stamp,
            self.history_stamp,
            self.legacy_history_stamp,
        );
        if let Err(error) = self.write_project() {
            self.restore_baseline_document();
            return Err(error);
        }
        match self.save_history() {
            Ok(()) => {
                self.refresh_baseline();
                Ok(())
            }
            Err(error) => {
                let restored = restore_project(&self.path, &before);
                self.restore_baseline_document();
                self.history_stamp = stamps.1;
                self.legacy_history_stamp = stamps.2;
                match restored {
                    Ok(()) => {
                        // The in-place restore has the old bytes but a fresh
                        // inode; baseline it as ours while history stays old.
                        self.project_stamp = file_stamp(&self.path);
                        Err(error)
                    }
                    Err(rollback) => {
                        // Restore failed: keep the pre-write project stamp so
                        // `changed_on_disk()` still sees the divergent disk
                        // instead of silently adopting it as ours.
                        self.project_stamp = stamps.0;
                        Err(SessionError::Io(std::io::Error::other(format!(
                            "{error}; restoring project {} failed: {rollback}",
                            self.path.display()
                        ))))
                    }
                }
            }
        }
    }

    /// Drop the undo stack and its sidecar (a rebuild).
    #[cfg(all(test, feature = "tui"))]
    pub fn reset_history(&mut self) {
        if let Backend::Direct { document, .. } = &mut self.backend {
            document
                .reset_history(&self.path)
                .expect("reset history in test helper");
            self.history_stamp = None;
            self.legacy_history_stamp = None;
        }
        self.refresh_baseline();
    }

    /// Replace the sidecar stacks (the TUI dump path).
    #[cfg(feature = "tui")]
    pub fn set_histories(&mut self, histories: Histories) {
        if let Backend::Direct { document, .. } = &mut self.backend {
            document.set_histories(histories);
        }
        self.refresh_baseline();
    }

    /// Save the parts a caller actually changed. A yank only needs the
    /// register; a playhead-only move needs the project but not the stack.
    pub fn save_if(&mut self, changed: bool, playhead_moved: bool) -> Result<(), SessionError> {
        if let Backend::Remote(remote) = &mut self.backend {
            return match remote.take_save_error() {
                Some(reason) => Err(SessionError::Remote(reason)),
                None => Ok(()),
            };
        }
        if changed {
            // Check both files before either write: a project saved under a
            // stale stack (or the reverse) is not a half-transaction.
            self.save_project_and_history()?;
        } else if playhead_moved {
            self.save_project()?;
        }
        if self.register_changed() {
            // A file writer got there first (`nile yank`): adopt its register
            // instead of overwriting it. The action that triggered this save
            // loses its register change, which is the no-clobber guarantee.
            self.adopt_register();
        } else if self.register_dirty() || self.register_touched {
            // Only a register-writing action (a yank, even to the same value)
            // writes the sidecar; a project/history save must leave its inode
            // stamp alone.
            self.save_register()?;
        }
        Ok(())
    }

    /// Whether the in-memory register differs from the last value read from
    /// or written to disk. A remote session keeps its register on the server.
    fn register_dirty(&self) -> bool {
        match &self.backend {
            Backend::Direct { register, .. } => register.as_ref() != self.register_saved.as_ref(),
            Backend::Remote(_) => false,
        }
    }

    /// Adopt a register a file writer changed, returning whether it did.
    /// The server clears its register owner on `true`: the on-disk register is
    /// the writer's now, not the previous connection's.
    pub fn adopt_foreign_register(&mut self) -> bool {
        if self.register_changed() {
            self.adopt_register();
            true
        } else {
            false
        }
    }

    /// Whether a file writer changed the register since we loaded or last
    /// saved it. A remote session leaves the file to the server.
    pub fn register_changed(&self) -> bool {
        !self.is_remote() && file_stamp(&register_path(&self.path)) != self.register_stamp
    }

    /// Take the register now on disk and re-baseline the stamp, so a later
    /// save writes from the file writer's state rather than its old snapshot.
    fn adopt_register(&mut self) {
        if self.is_remote() {
            return;
        }
        let register = load_register_without_migration(&self.path);
        self.set_register(register.clone());
        self.register_saved = register;
        self.register_stamp = file_stamp(&register_path(&self.path));
        self.register_touched = false;
    }
}
