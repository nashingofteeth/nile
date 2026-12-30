use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use nle_core::Project;
use nle_core::jobs::{BatchId, JobError, JobExport, JobProgress, JobRecord, JobState, now_secs};
use nle_protocol::Event;
use nle_store::{JobStore, output_identity};

use crate::serve::EventBus;

use super::JobRunner;

#[derive(Debug, thiserror::Error)]
pub(crate) enum QueueError {
    #[error(transparent)]
    Store(#[from] JobError),
    #[error("{0}")]
    Invalid(String),
}

pub(super) struct ActiveJob {
    pub(super) id: u64,
    pub(super) cancel: Arc<AtomicBool>,
    pub(super) progress: JobProgress,
}

#[derive(Default)]
pub(super) struct QueueState {
    pub(super) active: Option<ActiveJob>,
    /// A completed job whose terminal store update failed; the dispatcher
    /// retries the write and readers see the completed state meanwhile.
    pub(super) pending_finish: Option<JobRecord>,
}

/// What one retention pass did: the ids deleted (oldest first) and the ones
/// whose directory could not be deleted. A failure does not stop the pass.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct PruneReport {
    pub removed: Vec<u64>,
    pub failed: Vec<(u64, String)>,
}

pub(crate) struct JobQueue {
    pub(super) store: JobStore,
    pub(super) state: Mutex<QueueState>,
    pub(super) wake: Sender<()>,
    pub(super) run: Arc<JobRunner>,
    /// Worker events go here, not into `QueueState.events`: live connections
    /// receive them through their writer threads.
    pub(super) bus: Arc<EventBus>,
}

impl JobQueue {
    /// Queue a snapshot and wake the dispatcher. The snapshot is captured
    /// before the record, so a record always names a complete project.
    ///
    /// The queue lock covers both output guards and the record creation: two
    /// batches (or two clients) that picked the same path cannot both submit,
    /// because the client's preflight check is only advisory. The first guard
    /// refuses a path a live job owns (so a submit racing a just-published
    /// record names that job); the second refuses a path already on disk (a
    /// finished job's deliverable or any unrelated file). Both compare
    /// [`output_identity`], not the literal `PathBuf`, so a `..` or symlinked
    /// spelling cannot claim the same file twice.
    #[cfg(test)]
    pub(crate) fn submit(
        &self,
        project: &Project,
        sequence: u32,
        output: PathBuf,
        export: JobExport,
    ) -> Result<JobRecord, QueueError> {
        self.submit_in_batch(project, sequence, output, export, None)
    }

    /// Submit with an optional batch id/group recorded on the job and
    /// snapshot.
    pub(crate) fn submit_in_batch(
        &self,
        project: &Project,
        sequence: u32,
        output: PathBuf,
        export: JobExport,
        batch: Option<BatchId>,
    ) -> Result<JobRecord, QueueError> {
        let state = self.lock();
        let identity = output_identity(&output);
        // A finished job whose terminal write failed reads as its pending
        // terminal state everywhere else (`list`/`get`/`cancel`); overlay it
        // here too so its old `running` record does not block a resubmit.
        let mut jobs = self.store.list()?;
        if let Some(pending) = &state.pending_finish
            && let Some(job) = jobs.iter_mut().find(|job| job.id == pending.id)
        {
            *job = pending.clone();
        }
        if let Some(live) = jobs
            .into_iter()
            .find(|job| !job.state.is_terminal() && output_identity(&job.output) == identity)
        {
            return Err(QueueError::Invalid(format!(
                "job #{} already renders to {}; cancel it or pick another output",
                live.id,
                output.display()
            )));
        }
        // `canonicalize` above resolved an existing file (including a
        // symlink's target), so this is the durable "does the deliverable
        // already exist?" check. `symlink_metadata` also sees a dangling
        // symlink, which a no-replace publish would refuse anyway. The live
        // owner scan comes first so a submit racing a published-but-not-yet-
        // terminal record names that job.
        if std::fs::symlink_metadata(&identity).is_ok() {
            return Err(QueueError::Invalid(format!(
                "{} already exists; refusing to overwrite it",
                output.display()
            )));
        }
        let job = self
            .store
            .create_in_batch(project, sequence, output, export, batch)?;
        drop(state);
        let _ = self.wake.send(());
        Ok(job)
    }

    pub(crate) fn list(&self) -> Result<Vec<JobRecord>, QueueError> {
        let state = self.lock();
        let mut jobs = self.store.list()?;
        for job in &mut jobs {
            if let Some(active) = &state.active
                && job.id == active.id
            {
                job.state = JobState::Running;
                job.progress = active.progress;
            }
            if let Some(pending) = &state.pending_finish
                && job.id == pending.id
            {
                *job = pending.clone();
            }
        }
        Ok(jobs)
    }

    pub(crate) fn get(&self, id: u64) -> Result<JobRecord, QueueError> {
        let state = self.lock();
        let mut job = self
            .store
            .get(id)?
            .ok_or_else(|| QueueError::Invalid(format!("job #{id} not found")))?;
        if let Some(active) = &state.active
            && active.id == id
        {
            job.state = JobState::Running;
            job.progress = active.progress;
        }
        if let Some(pending) = &state.pending_finish
            && pending.id == id
        {
            job = pending.clone();
        }
        Ok(job)
    }

    /// Drop a queued job, or ask the running job's ffmpeg child to die. The
    /// worker owns the final state transition; cancellation of a running job
    /// returns `running` and reports `cancelled` via `job.changed` once the
    /// child has been reaped and the temp file removed.
    pub(crate) fn cancel(&self, id: u64) -> Result<JobRecord, QueueError> {
        let state = self.lock();
        if let Some(active) = &state.active
            && active.id == id
        {
            active.cancel.store(true, Ordering::Relaxed);
            drop(state);
            return self.get(id);
        }
        let mut job = self
            .store
            .get(id)?
            .ok_or_else(|| QueueError::Invalid(format!("job #{id} not found")))?;
        if let Some(pending) = &state.pending_finish
            && pending.id == id
        {
            return Err(QueueError::Invalid(format!(
                "job #{id} is already {}",
                pending.state.label()
            )));
        }
        // A running job always has an `active` entry. Seeing `running` here
        // means the worker has finished the child and is publishing the
        // terminal record; killing it now would race the publish.
        if job.state == JobState::Running {
            return Err(QueueError::Invalid(format!(
                "job #{id} is finishing; try again"
            )));
        }
        if job.state.is_terminal() {
            return Err(QueueError::Invalid(format!(
                "job #{id} is already {}",
                job.state.label()
            )));
        }
        job.state = JobState::Cancelled;
        job.finished_at = Some(now_secs());
        job.error = Some("cancelled while queued".to_string());
        self.store.update(&job)?;
        // A queued cancel is a terminal transition, so it must reach a
        // watcher on another connection; `job watch` would otherwise block
        // forever on a job that is already terminal. This is broadcast (not a
        // request-path event) even though a call triggered it.
        self.bus.emit(Event::JobChanged {
            id,
            state: job.state,
            report: job.report.clone(),
        });
        Ok(job)
    }

    /// Retain a terminal job's record and snapshot, or delete them. A
    /// queued/running job is not removable: cancel it first, so the worker
    /// cannot write into a directory that vanished underneath it.
    pub(crate) fn remove(&self, id: u64) -> Result<JobRecord, QueueError> {
        let mut state = self.lock();
        if let Some(active) = &state.active
            && active.id == id
        {
            return Err(QueueError::Invalid(format!(
                "job #{id} is running; cancel it first"
            )));
        }
        let mut job = self
            .store
            .get(id)?
            .ok_or_else(|| QueueError::Invalid(format!("job #{id} not found")))?;
        if let Some(pending) = state.pending_finish.clone()
            && pending.id == id
        {
            job = pending;
            self.store.remove(id)?;
            state.pending_finish = None;
            self.bus.discard_buffered_job(id);
            return Ok(job);
        }
        if job.state == JobState::Running {
            return Err(QueueError::Invalid(format!(
                "job #{id} is finishing; try again"
            )));
        }
        if !job.state.is_terminal() {
            return Err(QueueError::Invalid(format!(
                "job #{id} is {}; cancel it first",
                job.state.label()
            )));
        }
        self.store.remove(id)?;
        // A terminal event for a record that no longer exists would confuse a
        // poller; drop only this id's buffered notifications.
        self.bus.discard_buffered_job(id);
        Ok(job)
    }

    /// Retention: delete terminal jobs beyond the newest `keep` (and, when
    /// set, older than `older_than_days`). Queued/running jobs are never
    /// candidates; holding the state lock keeps `begin_next` from promoting a
    /// queued job between the plan and the deletions, so a job cannot start
    /// inside a directory being removed.
    ///
    /// A failure does not abort the pass: the report names the ids that were
    /// removed and the ones that were not, so a caller can report both.
    #[cfg(test)]
    pub(crate) fn prune(
        &self,
        keep: u64,
        older_than_days: Option<u64>,
    ) -> Result<PruneReport, QueueError> {
        self.prune_in_batch(keep, older_than_days, None)
    }

    /// Prune retention restricted to one batch id/group.
    pub(crate) fn prune_in_batch(
        &self,
        keep: u64,
        older_than_days: Option<u64>,
        batch: Option<BatchId>,
    ) -> Result<PruneReport, QueueError> {
        // Hold the queue lock so `begin_next` cannot promote a queued job
        // between the plan and the deletions.
        let mut guard = self.lock();
        let mut jobs = self.store.list()?;
        if let Some(pending) = &guard.pending_finish
            && let Some(job) = jobs.iter_mut().find(|job| job.id == pending.id)
        {
            *job = pending.clone();
        }
        let keep = usize::try_from(keep).unwrap_or(usize::MAX);
        let planned = nle_core::jobs::prune_plan_in_batch(
            &jobs,
            keep,
            older_than_days,
            now_secs(),
            batch.as_ref(),
        );
        let mut report = PruneReport::default();
        for id in planned {
            match self.store.remove(id) {
                Ok(()) => {
                    report.removed.push(id);
                    // Drop the in-memory overlay with the record it shadows:
                    // otherwise `begin_next` would retry its terminal write,
                    // recreating the deleted job directory and emitting an
                    // event for a job that no longer exists.
                    if guard
                        .pending_finish
                        .as_ref()
                        .is_some_and(|pending| pending.id == id)
                    {
                        guard.pending_finish = None;
                    }
                    self.bus.discard_buffered_job(id);
                }
                Err(error) => report.failed.push((id, error.to_string())),
            }
        }
        Ok(report)
    }

    #[cfg(test)]
    pub(crate) fn bus(&self) -> Arc<EventBus> {
        Arc::clone(&self.bus)
    }
}
