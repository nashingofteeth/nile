use super::*;

mod publish;
mod queue;
mod startup;
mod store;

    use super::publish::{
        COPY_CHUNK, PublishError, copy_no_replace, publish_job_output, publish_no_replace,
    };
    use super::queue::output_identity;
    use nle_core::{Project, Seconds};
    use nle_protocol::Event;
    use nle_core::jobs::{JobExport, JobRecord, JobState, JobStore, copy_path, partial_path};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, mpsc};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{Receiver, Sender};
    use std::time::Duration;

    fn seeded() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("nile.json");
        let mut project = Project::new();
        project.fps = Some(Seconds::from_integer(30));
        project.save(&path).expect("save project");
        (dir, path)
    }

    /// A runner that reports its job id, then waits for `release`.
    fn gated_runner() -> (Arc<JobRunner>, Receiver<u64>, Sender<()>, Arc<AtomicBool>) {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Arc::new(Mutex::new(release_rx));
        let overlap = Arc::new(AtomicBool::new(false));
        let seen = Arc::new(AtomicBool::new(false));
        let overlap_seen = Arc::clone(&overlap);
        let overlap_flag = Arc::clone(&seen);
        let run: Arc<JobRunner> = Arc::new(move |_store, job, cancel, _progress| {
            if overlap_flag.swap(true, Ordering::SeqCst) {
                overlap_seen.store(true, Ordering::SeqCst);
            }
            let _ = started_tx.send(job.id);
            loop {
                if cancel.load(Ordering::Relaxed) {
                    overlap_flag.store(false, Ordering::SeqCst);
                    return Err(JobRunError::Cancelled);
                }
                let rx = release_rx.lock().unwrap();
                match rx.recv_timeout(Duration::from_millis(10)) {
                    Ok(()) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            overlap_flag.store(false, Ordering::SeqCst);
            Ok(None)
        });
        (run, started_rx, release_tx, overlap)
    }

    fn wait_for<T>(rx: &Receiver<T>, what: &str) -> T {
        rx.recv_timeout(Duration::from_secs(5))
            .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
    }

    fn quick_runner() -> Arc<JobRunner> {
        Arc::new(|_store, _job, _cancel, _progress| Ok(None))
    }

    fn wait_done(queue: &JobQueue, id: u64) -> JobRecord {
        for _ in 0..200 {
            let job = queue.get(id).expect("get");
            if job.state.is_terminal() {
                return job;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("job #{id} never finished");
    }
