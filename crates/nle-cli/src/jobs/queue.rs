use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use nle_core::Project;
use nle_core::jobs::{JobError, JobExport, JobProgress, JobRecord, JobState, JobStore, now_secs};
use nle_protocol::Event;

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
    pub(super) events: Vec<Event>,
}

/// What one retention pass did: the ids deleted (oldest first) and the ones
/// whose directory could not be deleted. A failure does not stop the pass.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct PruneReport {
    pub removed: Vec<u64>,
    pub failed: Vec<(u64, String)>,
}

/// Durable identity of a render target.
///
/// An existing path is canonicalized whole, so a symlinked final file aliases
/// the file it points at. A path that does not exist yet keeps its canonical
/// parent plus file name, so `dir/x.mp4`, `dir/../dir/x.mp4` and a symlinked
/// `dir` all name one future output. A record is created only after the
/// handler made the parent, so `canonicalize` normally succeeds; a direct
/// caller with a missing parent falls back to the lexical path and
/// `store.create` reports the real error.
pub(super) fn output_identity(output: &Path) -> PathBuf {
    if let Ok(existing) = output.canonicalize() {
        return existing;
    }
    let Some(name) = output.file_name() else {
        return output.to_path_buf();
    };
    let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) else {
        return output.to_path_buf();
    };
    parent
        .canonicalize()
        .map(|parent| parent.join(name))
        .unwrap_or_else(|_| output.to_path_buf())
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
    pub(crate) fn submit(
        &self,
        project: &Project,
        sequence: u32,
        output: PathBuf,
        export: JobExport,
    ) -> Result<JobRecord, QueueError> {
        let state = self.lock();
        let identity = output_identity(&output);
        if let Some(live) = self
            .store
            .list()?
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
        let job = self.store.create(project, sequence, output, export)?;
        drop(state);
        let _ = self.wake.send(());
        Ok(job)
    }

    pub(crate) fn list(&self) -> Result<Vec<JobRecord>, QueueError> {
        let mut jobs = self.store.list()?;
        let state = self.lock();
        if let Some(active) = &state.active
            && let Some(job) = jobs.iter_mut().find(|job| job.id == active.id)
        {
            job.state = JobState::Running;
            job.progress = active.progress;
        }
        Ok(jobs)
    }

    pub(crate) fn get(&self, id: u64) -> Result<JobRecord, QueueError> {
        let mut job = self
            .store
            .get(id)?
            .ok_or_else(|| QueueError::Invalid(format!("job #{id} not found")))?;
        let state = self.lock();
        if let Some(active) = &state.active
            && active.id == id
        {
            job.state = JobState::Running;
            job.progress = active.progress;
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
        let job = self
            .store
            .get(id)?
            .ok_or_else(|| QueueError::Invalid(format!("job #{id} not found")))?;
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
        // poller; drop only this id's queued notifications. Request-path
        // events live here; worker events are buffered in the bus until a
        // connection registers, so clear both.
        state.events.retain(|event| event_job_id(event) != Some(id));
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
    pub(crate) fn prune(
        &self,
        keep: u64,
        older_than_days: Option<u64>,
    ) -> Result<PruneReport, QueueError> {
        let mut state = self.lock();
        let jobs = self.store.list()?;
        let keep = usize::try_from(keep).unwrap_or(usize::MAX);
        let planned = nle_core::jobs::prune_plan(&jobs, keep, older_than_days, now_secs());
        let mut report = PruneReport::default();
        for id in planned {
            match self.store.remove(id) {
                Ok(()) => {
                    report.removed.push(id);
                    state.events.retain(|event| event_job_id(event) != Some(id));
                    self.bus.discard_buffered_job(id);
                }
                Err(error) => report.failed.push((id, error.to_string())),
            }
        }
        Ok(report)
    }

    /// The connection's own request-path events (`job.cancel`, `job.remove`,
    /// `job.prune`), returned on that connection's reply. Worker progress and
    /// terminal events travel through [`EventBus`] instead.
    pub(crate) fn take_events(&self) -> Vec<Event> {
        std::mem::take(&mut self.lock().events)
    }

    #[cfg(test)]
    pub(crate) fn bus(&self) -> Arc<EventBus> {
        Arc::clone(&self.bus)
    }
}

/// The job id a notification refers to, for retention cleanup.
fn event_job_id(event: &Event) -> Option<u64> {
    match event {
        Event::JobProgress { id, .. } | Event::JobChanged { id, .. } => Some(*id),
        _ => None,
    }
}
