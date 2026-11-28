use std::path::PathBuf;

use nle_core::jobs::{JobExport, JobRecord};

use super::{Backend, Session, SessionError};

impl Session {
    /// The durable job queue is server state: a direct (file-backed) session
    /// has no worker and must say so instead of pretending it queued anything.
    fn jobs_need_server() -> SessionError {
        SessionError::Remote("jobs need a running `nile serve` for this project".into())
    }

    #[allow(dead_code)] // TUI job panel
    pub fn jobs(&mut self) -> Result<Vec<JobRecord>, SessionError> {
        match &mut self.backend {
            Backend::Direct { .. } => Err(Self::jobs_need_server()),
            Backend::Remote(remote) => {
                let list = remote
                    .call(|client| client.jobs())
                    .map_err(|e| SessionError::Remote(e.to_string()))?;
                Ok(list.jobs)
            }
        }
    }

    #[allow(dead_code)] // TUI job panel (`o` refetches the live record)
    pub fn job(&mut self, id: u64) -> Result<JobRecord, SessionError> {
        match &mut self.backend {
            Backend::Direct { .. } => Err(Self::jobs_need_server()),
            Backend::Remote(remote) => remote
                .call(|client| client.job(id))
                .map_err(|e| SessionError::Remote(e.to_string())),
        }
    }

    #[allow(dead_code)] // TUI job panel
    pub fn cancel_job(&mut self, id: u64) -> Result<JobRecord, SessionError> {
        match &mut self.backend {
            Backend::Direct { .. } => Err(Self::jobs_need_server()),
            Backend::Remote(remote) => remote
                .call(|client| client.cancel_job(id))
                .map_err(|e| SessionError::Remote(e.to_string())),
        }
    }

    /// Snapshot and queue the server's current project. The client sends its
    /// own revision; a stale TUI gets the typed conflict rather than a
    /// snapshot of a project the user has not seen.
    #[allow(dead_code)] // CLI submits through the client; kept for a TUI `:job submit`
    pub fn submit_job(
        &mut self,
        output: PathBuf,
        sequence: u32,
        export: JobExport,
    ) -> Result<JobRecord, SessionError> {
        match &mut self.backend {
            Backend::Direct { .. } => Err(Self::jobs_need_server()),
            Backend::Remote(remote) => {
                let revision = remote.revision;
                remote
                    .call(|client| client.submit_job(revision, output, sequence, export))
                    .map_err(|e| SessionError::Remote(e.to_string()))
            }
        }
    }
}
