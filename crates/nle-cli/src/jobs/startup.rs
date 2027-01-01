use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, MutexGuard};

use nle_core::jobs::{JobProgress, JobRecord, JobState, now_secs};
use nle_protocol::Event;
use nle_store::JobStore;

use crate::log;
use crate::serve::EventBus;
#[cfg(test)]
use crate::serve::new_bus;

use super::queue::{ActiveJob, JobQueue, QueueError, QueueState};
use super::render::{JobRunError, JobRunner, RenderTempGuard, run_export_job, total_frames};

impl JobQueue {
    /// Open the durable store, recover it, and start the dispatcher. The
    /// caller keeps the `Arc` for the server's lifetime.
    #[cfg(test)]
    pub(crate) fn start(project_path: &Path) -> Result<Arc<Self>, QueueError> {
        Self::start_on(project_path, new_bus())
    }

    /// Open the durable store, recover it, and start the dispatcher with the
    /// server's bus. `nile serve` creates one bus for the handler and the
    /// queue so worker events reach live connections instead of waiting for
    /// the next call.
    pub(crate) fn start_on(
        project_path: &Path,
        bus: Arc<EventBus>,
    ) -> Result<Arc<Self>, QueueError> {
        Self::start_with_bus(project_path, Arc::new(run_export_job), bus)
    }

    /// Open the durable store for reads only: no recovery, no dispatcher and
    /// no worker thread. `nile mcp` exposes `job.list`/`job.get`; starting
    /// the queue there would execute a queued render and rewrite a crashed
    /// `running` record, both of which belong to the serving process.
    pub(crate) fn read_only_on(
        project_path: &Path,
        bus: Arc<EventBus>,
    ) -> Result<Arc<Self>, QueueError> {
        // The receiver is dropped immediately, so a stray submit can never
        // wake a dispatcher; the exposed read paths never send anyway.
        let (wake, _rx) = mpsc::channel();
        Ok(Arc::new(Self {
            store: JobStore::at(project_path),
            state: Mutex::new(QueueState::default()),
            wake,
            run: Arc::new(run_export_job),
            bus,
        }))
    }

    /// [`JobQueue::start`] with an injected renderer (tests).
    #[cfg(test)]
    pub(crate) fn start_with(
        project_path: &Path,
        run: Arc<JobRunner>,
    ) -> Result<Arc<Self>, QueueError> {
        Self::start_with_bus(project_path, run, new_bus())
    }

    fn start_with_bus(
        project_path: &Path,
        run: Arc<JobRunner>,
        bus: Arc<EventBus>,
    ) -> Result<Arc<Self>, QueueError> {
        let store = JobStore::at(project_path);
        let recovery = store.recover()?;
        for skipped in &recovery.skipped {
            log::line(&format!(
                "job queue: skipping unreadable record ({skipped}); directory kept"
            ));
        }
        // Recovery has flipped every `running` record terminal, so its temp is
        // now provably stale. Queued records were never started (no temp); the
        // sweep still refuses to touch them by construction.
        let sweep = store.sweep_temps(&recovery.jobs);
        for path in &sweep.removed {
            log::line(&format!(
                "job queue: removed orphan render temp {}",
                path.display()
            ));
        }
        for (path, error) in &sweep.failed {
            log::line(&format!(
                "job queue: could not remove orphan temp {}: {error}",
                path.display()
            ));
        }
        let (wake, rx) = mpsc::channel();
        let queue = Arc::new(Self {
            store,
            state: Mutex::new(QueueState::default()),
            wake,
            run,
            bus,
        });
        // Only this startup's flips: a historical `interrupted` record is not
        // news and must not be re-announced on every serve. Emitting on the
        // bus (not into `QueueState.events`) means a client that was already
        // connected during recovery sees the change immediately.
        for job in recovery.interrupted {
            queue.bus.emit(Event::JobChanged {
                id: job.id,
                state: job.state,
                report: job.report,
            });
        }
        let worker = Arc::clone(&queue);
        std::thread::Builder::new()
            .name("nile-jobs".into())
            .spawn(move || worker.dispatch(rx))
            .map_err(|e| QueueError::Invalid(format!("could not start the job worker: {e}")))?;
        Ok(queue)
    }

    pub(super) fn lock(&self) -> MutexGuard<'_, QueueState> {
        // A panicked render must not brick status reads; the worker's own
        // panic is caught in `dispatch`.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Pick the oldest queued job, mark it running and hand back its cancel
    /// flag. The store write happens under the same lock as cancellation, so
    /// a cancel cannot slip between "queued" and "running".
    pub(super) fn begin_next(&self) -> Option<(JobRecord, Arc<AtomicBool>, u64)> {
        let mut state = self.lock();
        let pending_ids: Vec<u64> = state.pending_finish.keys().copied().collect();
        for id in pending_ids {
            let Some(pending) = state.pending_finish.get(&id).cloned() else {
                continue;
            };
            match self.store.update(&pending) {
                Ok(()) => {
                    state.pending_finish.remove(&id);
                    self.bus.emit(Event::JobChanged {
                        id: pending.id,
                        state: pending.state,
                        report: pending.report.clone(),
                    });
                }
                Err(e) => {
                    log::line(&format!("job queue: finish #{}: {e}", pending.id));
                    // Keep every pending record for the next retry, but still
                    // scan the queue: one finished job's failed write must not
                    // block a healthy queued job behind it.
                }
            }
        }
        if state.active.is_some() {
            return None;
        }
        let jobs = match self.store.list() {
            Ok(jobs) => jobs,
            Err(e) => {
                log::line(&format!("job queue: {e}"));
                return None;
            }
        };
        for mut job in jobs
            .into_iter()
            .filter(|j| j.state == JobState::Queued && !state.pending_finish.contains_key(&j.id))
        {
            let mut snapshot = match self.store.load_snapshot(&job) {
                Ok(project) => project,
                Err(e) => {
                    // A broken snapshot fails just this job; the next queued
                    // one must still run.
                    self.fail_queued(job, format!("snapshot could not be loaded: {e}"));
                    continue;
                }
            };
            // `total_frames` reads `timeline.end()` of the *active* sequence;
            // the snapshot's stored active sequence need not be the job's.
            let sequence = job.sequence;
            if let Err(e) = snapshot.select_sequence(sequence) {
                self.fail_queued(job, format!("sequence #{sequence}: {e}"));
                continue;
            }
            let total = total_frames(&snapshot);
            job.state = JobState::Running;
            job.started_at = Some(now_secs());
            job.finished_at = None;
            job.progress = JobProgress { done: 0, total };
            job.error = None;
            if let Err(e) = self.store.update(&job) {
                log::line(&format!("job queue: mark running: {e}"));
                continue;
            }
            let cancel = Arc::new(AtomicBool::new(false));
            state.active = Some(ActiveJob {
                id: job.id,
                cancel: Arc::clone(&cancel),
                progress: job.progress,
            });
            self.bus.emit(Event::JobProgress {
                id: job.id,
                state: JobState::Running,
                progress: job.progress,
            });
            return Some((job, cancel, total));
        }
        None
    }

    pub(super) fn finish(
        &self,
        mut job: JobRecord,
        total: u64,
        result: Result<Option<PathBuf>, JobRunError>,
    ) {
        let mut state = self.lock();
        job.finished_at = Some(now_secs());
        // The total computed from the job's own snapshot sequence is the only
        // one finish may report; a stale record value would drift from the
        // progress events.
        job.progress.total = total;
        match result {
            Ok(report) => {
                job.state = JobState::Done;
                job.progress.done = total;
                job.report = report;
                job.error = None;
            }
            Err(JobRunError::Cancelled) => {
                job.state = JobState::Cancelled;
                job.error = Some("cancelled while running".to_string());
            }
            Err(JobRunError::Failed(why)) => {
                job.state = JobState::Failed;
                job.error = Some(why);
            }
        }
        if let Err(e) = self.store.update(&job) {
            log::line(&format!("job queue: finish #{}: {e}", job.id));
            state.active = None;
            state.pending_finish.insert(job.id, job);
            return;
        }
        state.active = None;
        // Emit while the state lock is still held: a `job.get` that sees the
        // terminal record therefore cannot race ahead of this connection's
        // event, and a no-connection buffer is complete before the caller
        // observes the durable state.
        self.bus.emit(Event::JobChanged {
            id: job.id,
            state: job.state,
            report: job.report.clone(),
        });
    }

    /// Persist a queued job's terminal failure before announcing it. A write
    /// failure leaves the durable record queued for a later wake instead of
    /// emitting a state the store never recorded.
    fn fail_queued(&self, mut job: JobRecord, error: String) {
        job.state = JobState::Failed;
        job.finished_at = Some(now_secs());
        job.error = Some(error);
        if let Err(e) = self.store.update(&job) {
            log::line(&format!("job queue: fail #{}: {e}", job.id));
            return;
        }
        self.bus.emit(Event::JobChanged {
            id: job.id,
            state: job.state,
            report: None,
        });
    }

    pub(super) fn progress(&self, id: u64, done: u64, total: u64) {
        let mut state = self.lock();
        let progress = match state.active.as_mut() {
            Some(active) if active.id == id => {
                active.progress = JobProgress { done, total };
                active.progress
            }
            _ => return,
        };
        self.bus.emit(Event::JobProgress {
            id,
            state: JobState::Running,
            progress,
        });
    }

    fn dispatch(self: Arc<Self>, rx: Receiver<()>) {
        loop {
            while let Some((job, cancel, total)) = self.begin_next() {
                let id = job.id;
                let report = {
                    let run = Arc::clone(&self.run);
                    let mut progress = |done: u64, total: u64| self.progress(id, done, total);
                    // A buggy renderer panic becomes a failed job, not a dead
                    // queue; the store is the source of truth.
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let _cleanup = RenderTempGuard::new(&job.output, id);
                        (run)(&self.store, &job, &cancel, &mut progress)
                    }))
                    .unwrap_or_else(|_| Err(JobRunError::Failed("render worker panicked".into())))
                };
                self.finish(job, total, report);
            }
            match rx.recv() {
                Ok(()) => {}
                // The sender lives in the queue this worker owns, so this is
                // only reachable if the channel is closed by a future stop
                // path; either way no one can enqueue more work.
                Err(_) => return,
            }
        }
    }
}
