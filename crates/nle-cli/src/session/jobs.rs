use nle_core::jobs::JobRecord;

use super::{Backend, Session, SessionError};

impl Session {
    /// The durable job queue is server state: a direct (file-backed) session
    /// has no worker and must say so instead of pretending it queued anything.
    fn jobs_need_server() -> SessionError {
        SessionError::Remote("jobs need a running `nile serve` for this project".into())
    }

    #[cfg(feature = "tui")]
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

    #[cfg(feature = "tui")]
    pub fn job(&mut self, id: u64) -> Result<JobRecord, SessionError> {
        match &mut self.backend {
            Backend::Direct { .. } => Err(Self::jobs_need_server()),
            Backend::Remote(remote) => remote
                .call(|client| client.job(id))
                .map_err(|e| SessionError::Remote(e.to_string())),
        }
    }

    #[cfg(feature = "tui")]
    pub fn cancel_job(&mut self, id: u64) -> Result<JobRecord, SessionError> {
        match &mut self.backend {
            Backend::Direct { .. } => Err(Self::jobs_need_server()),
            Backend::Remote(remote) => remote
                .call(|client| client.cancel_job(id))
                .map_err(|e| SessionError::Remote(e.to_string())),
        }
    }
}
