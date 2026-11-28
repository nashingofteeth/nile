use std::path::Path;

use nle_protocol::{JobList, Reply, RpcError};

use crate::jobs::QueueError;

use super::ServeHandler;

impl ServeHandler {
    /// Queue an export of the project **as it is now**. CAS guards that the
    /// client named the revision it saw; the snapshot is written before the
    /// record, so an edit after submit cannot change this render.
    ///
    /// The snapshot is project data written from memory, so a failed save or
    /// a panicked handler must gate it like a model write: rendering a
    /// half-applied, unsaved state would make the read-only latch a lie.
    pub(super) fn job_submit(
        &mut self,
        base_revision: u64,
        output: &Path,
        sequence: u32,
        export: nle_core::jobs::JobExport,
    ) -> Result<Reply, RpcError> {
        self.ensure_writable()?;
        self.check_revision(base_revision)?;
        let output = crate::cmd::import::expand_tilde(output);
        if !output.is_absolute() {
            return Err(RpcError::invalid_params(
                "job output must be absolute (the server's cwd may differ from the client's)",
            ));
        }
        if self.session.project().sequence(sequence).is_none() {
            return Err(RpcError::invalid_params(format!(
                "sequence #{sequence} not found"
            )));
        }
        if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty())
            && let Err(e) = std::fs::create_dir_all(parent)
        {
            return Err(RpcError::internal(format!(
                "create {}: {e}",
                parent.display()
            )));
        }
        let job = self
            .jobs
            .submit(self.session.project(), sequence, output, export)
            .map_err(queue_rpc)?;
        Ok(Reply::Job(job))
    }

    pub(super) fn job_list(&self) -> Result<Reply, RpcError> {
        let jobs = self.jobs.list().map_err(queue_rpc)?;
        Ok(Reply::Jobs(JobList::new(self.session.revision(), jobs)))
    }

    pub(super) fn job_get(&self, id: u64) -> Result<Reply, RpcError> {
        Ok(Reply::Job(self.jobs.get(id).map_err(queue_rpc)?))
    }

    pub(super) fn job_cancel(&self, id: u64) -> Result<Reply, RpcError> {
        Ok(Reply::Job(self.jobs.cancel(id).map_err(queue_rpc)?))
    }

    /// Retention: delete a terminal job's record + snapshot. The removed
    /// record is returned so a client can report what went away.
    pub(super) fn job_remove(&self, id: u64) -> Result<Reply, RpcError> {
        Ok(Reply::Job(self.jobs.remove(id).map_err(queue_rpc)?))
    }

    /// Retention across jobs: the queue owns the plan (terminal only), so a
    /// stale client cannot name a running job here. A failed directory is
    /// reported alongside the ids that were removed, not as a lost result.
    pub(super) fn job_prune(
        &self,
        keep: u64,
        older_than_days: Option<u64>,
    ) -> Result<Reply, RpcError> {
        let report = self.jobs.prune(keep, older_than_days).map_err(queue_rpc)?;
        Ok(Reply::Pruned(nle_protocol::JobPruneReply {
            removed: report.removed,
            failed: report
                .failed
                .into_iter()
                .map(|(id, error)| nle_protocol::JobPruneFailure { id, error })
                .collect(),
        }))
    }
}

/// A store failure is the server's; an unknown/terminal job id is the
/// caller's (the same split as `media.add` and `annotation.check`).
fn queue_rpc(error: QueueError) -> RpcError {
    match error {
        QueueError::Invalid(message) => RpcError::invalid_params(message),
        QueueError::Store(e) => RpcError::internal(e.to_string()),
    }
}
