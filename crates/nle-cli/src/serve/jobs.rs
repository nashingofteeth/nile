use std::path::Path;

use nle_core::jobs::BatchId;
use nle_protocol::{Call, JobList, Reply, RpcError};

use crate::jobs::QueueError;

use super::ServeHandler;

impl ServeHandler {
    /// Dispatch the durable job methods; the handler delegates them here so
    /// its call match stays focused on the model surface.
    pub(super) fn job_call(&mut self, call: &Call) -> Result<Reply, RpcError> {
        match call {
            Call::JobSubmit {
                base_revision,
                output,
                sequence,
                export,
                batch,
            } => self.job_submit_in_batch(
                *base_revision,
                output,
                *sequence,
                export.clone(),
                batch.clone(),
            ),
            Call::JobList => self.job_list(),
            Call::JobGet { id } => self.job_get(*id),
            Call::JobCancel { id } => self.job_cancel(*id),
            Call::JobRemove { id } => self.job_remove(*id),
            Call::JobPrune {
                keep,
                older_than_days,
                batch,
            } => self.job_prune_in_batch(*keep, *older_than_days, batch.clone()),
            _ => unreachable!("job_call only receives job methods"),
        }
    }

    /// Test-only wrapper for [`ServeHandler::job_submit_in_batch`] without a
    /// batch id.
    #[cfg(test)]
    pub(super) fn job_submit(
        &mut self,
        base_revision: u64,
        output: &Path,
        sequence: u32,
        export: nle_core::jobs::JobExport,
    ) -> Result<Reply, RpcError> {
        self.job_submit_in_batch(base_revision, output, sequence, export, None)
    }

    /// Queue an export of the project **as it is now**. CAS guards that the
    /// client named the revision it saw; the snapshot is written before the
    /// record, so an edit after submit cannot change this render.
    ///
    /// The snapshot is project data written from memory, so a failed save or
    /// a panicked handler must gate it like a model write: rendering a
    /// half-applied, unsaved state would make the read-only latch a lie.
    /// Record an optional batch id/group on the job.
    pub(super) fn job_submit_in_batch(
        &mut self,
        base_revision: u64,
        output: &Path,
        sequence: u32,
        export: nle_core::jobs::JobExport,
        batch: Option<BatchId>,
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
            .submit_in_batch(self.session.project(), sequence, output, export, batch)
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
    #[cfg(test)]
    pub(super) fn job_prune(
        &self,
        keep: u64,
        older_than_days: Option<u64>,
    ) -> Result<Reply, RpcError> {
        self.job_prune_in_batch(keep, older_than_days, None)
    }

    /// Prune terminal jobs restricted to one batch id/group.
    pub(super) fn job_prune_in_batch(
        &self,
        keep: u64,
        older_than_days: Option<u64>,
        batch: Option<BatchId>,
    ) -> Result<Reply, RpcError> {
        let report = self
            .jobs
            .prune_in_batch(keep, older_than_days, batch)
            .map_err(queue_rpc)?;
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
