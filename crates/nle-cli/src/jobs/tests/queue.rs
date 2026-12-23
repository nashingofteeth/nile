use super::*;

#[test]
fn jobs_run_one_at_a_time_in_submission_order() {
    let (_dir, path) = seeded();
    let store = JobStore::at(&path);
    let project = Project::load(&path).unwrap();
    for n in 0..3 {
        store
            .create(
                &project,
                1,
                PathBuf::from(format!("/tmp/{n}.mp4")),
                JobExport::default(),
            )
            .unwrap();
    }
    let (run, started, release, overlap) = gated_runner();
    let queue = JobQueue::start_with(&path, run).expect("queue");
    assert_eq!(wait_for(&started, "first job"), 1);
    release.send(()).unwrap();
    assert_eq!(wait_for(&started, "second job"), 2);
    release.send(()).unwrap();
    assert_eq!(wait_for(&started, "third job"), 3);
    release.send(()).unwrap();
    // Let the last finish.
    let mut states = Vec::new();
    for _ in 0..200 {
        states = queue.list().unwrap().into_iter().map(|j| j.state).collect();
        if states.iter().all(|s| s.is_terminal()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(states, vec![JobState::Done; 3]);
    assert!(!overlap.load(Ordering::SeqCst), "two jobs ran at once");
    let events = queue.bus.take_buffered();
    assert!(events.iter().any(|e| matches!(
        e,
        Event::JobChanged {
            id: 3,
            state: JobState::Done,
            ..
        }
    )));
}

#[test]
fn cancelling_a_queued_job_never_runs_it() {
    let (_dir, path) = seeded();
    let store = JobStore::at(&path);
    let project = Project::load(&path).unwrap();
    for n in 0..2 {
        store
            .create(
                &project,
                1,
                PathBuf::from(format!("/tmp/{n}.mp4")),
                JobExport::default(),
            )
            .unwrap();
    }
    let (run, started, release, _overlap) = gated_runner();
    let queue = JobQueue::start_with(&path, run).expect("queue");
    assert_eq!(wait_for(&started, "first job"), 1);
    let cancelled = queue.cancel(2).expect("cancel queued");
    assert_eq!(cancelled.state, JobState::Cancelled);
    assert!(cancelled.error.as_deref().unwrap().contains("queued"));
    release.send(()).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(queue.get(2).unwrap().state, JobState::Cancelled);
    assert!(
        queue.cancel(2).is_err(),
        "terminal jobs refuse another cancel"
    );
}

#[test]
fn cancelling_a_running_job_kills_it_and_reports_cancelled() {
    let (_dir, path) = seeded();
    let store = JobStore::at(&path);
    let project = Project::load(&path).unwrap();
    store
        .create(
            &project,
            1,
            PathBuf::from("/tmp/run.mp4"),
            JobExport::default(),
        )
        .unwrap();
    let (run, started, _release, _overlap) = gated_runner();
    let queue = JobQueue::start_with(&path, run).expect("queue");
    assert_eq!(wait_for(&started, "running job"), 1);
    let reply = queue.cancel(1).expect("cancel running");
    assert_eq!(reply.state, JobState::Running, "kill is asynchronous");
    let mut state = JobState::Running;
    for _ in 0..200 {
        state = queue.get(1).unwrap().state;
        if state == JobState::Cancelled {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(state, JobState::Cancelled);
    assert!(queue.bus.take_buffered().iter().any(|e| matches!(
        e,
        Event::JobChanged {
            id: 1,
            state: JobState::Cancelled,
            ..
        }
    )));
}

#[test]
fn an_unknown_job_is_an_invalid_request() {
    let (_dir, path) = seeded();
    let queue = JobQueue::start(&path).expect("queue");
    let error = queue.get(99).expect_err("unknown");
    assert!(matches!(error, QueueError::Invalid(_)));
    assert!(error.to_string().contains("not found"));
    assert!(queue.cancel(99).is_err());
    assert!(queue.remove(99).is_err());
}

#[test]
fn progress_total_and_finish_use_the_jobs_own_sequence() {
    let (_dir, path) = seeded();
    let store = JobStore::at(&path);
    let mut project = Project::load(&path).unwrap();
    let second = project
        .add_sequence("Second", Some(Seconds::from_integer(24)), None)
        .unwrap();
    let sequence = project.sequence_mut(second).unwrap();
    sequence.timeline.video_track_mut().unwrap().segments =
        vec![nle_core::timeline::Segment::Gap(nle_core::timeline::Gap {
            duration: Seconds::from_integer(2),
        })];
    // The snapshot's active sequence is 1; the job renders 2 (24 fps × 2 s
    // = 48 frames, not 30 fps × 0 s from the active sequence).
    let job = store
        .create(
            &project,
            second,
            PathBuf::from("/tmp/second.mp4"),
            JobExport::default(),
        )
        .unwrap();
    let (run, started, release, _overlap) = gated_runner();
    let queue = JobQueue::start_with(&path, run).expect("queue");
    assert_eq!(wait_for(&started, "job"), job.id);
    assert_eq!(queue.get(job.id).unwrap().progress.total, 48);
    release.send(()).unwrap();
    let done = wait_done(&queue, job.id);
    assert_eq!(done.state, JobState::Done);
    assert_eq!(done.progress.total, 48);
    assert_eq!(done.progress.done, 48);
}

#[test]
fn repeated_progress_coalesces_and_terminal_events_stay_ordered() {
    let (_dir, path) = seeded();
    let store = JobStore::at(&path);
    let project = Project::load(&path).unwrap();
    let job = store
        .create(
            &project,
            1,
            PathBuf::from("/tmp/p.mp4"),
            JobExport::default(),
        )
        .unwrap();
    let (run, started, release, _overlap) = gated_runner();
    let queue = JobQueue::start_with(&path, run).expect("queue");
    assert_eq!(wait_for(&started, "job"), job.id);
    for done in 1..=5 {
        queue.progress(job.id, done * 10, 100);
    }
    let events = queue.bus.take_buffered();
    let progress: Vec<_> = events
        .iter()
        .filter(|event| matches!(event, Event::JobProgress { id, .. } if *id == job.id))
        .collect();
    assert_eq!(progress.len(), 1, "one coalesced progress row: {events:?}");
    assert!(
        matches!(
            progress[0],
            Event::JobProgress { progress, .. } if progress.done == 50 && progress.total == 100
        ),
        "{events:?}"
    );

    // A progress event pending when the job finishes keeps its place
    // before the terminal one.
    queue.progress(job.id, 90, 100);
    release.send(()).unwrap();
    let _ = wait_done(&queue, job.id);
    let events = queue.bus.take_buffered();
    let progress_at = events
        .iter()
        .position(|event| matches!(event, Event::JobProgress { id, .. } if *id == job.id))
        .expect("pending progress");
    let changed = events
        .iter()
        .position(|event| matches!(event, Event::JobChanged { id, .. } if *id == job.id))
        .expect("terminal event");
    assert!(
        progress_at < changed,
        "progress must precede the terminal event: {events:?}"
    );
    assert!(
        !events[changed + 1..]
            .iter()
            .any(|event| matches!(event, Event::JobProgress { id, .. } if *id == job.id)),
        "no progress after the terminal event: {events:?}"
    );
}
#[test]
fn remove_only_terminal_jobs() {
    let (_dir, path) = seeded();
    let store = JobStore::at(&path);
    let project = Project::load(&path).unwrap();
    for n in 0..2 {
        store
            .create(
                &project,
                1,
                PathBuf::from(format!("/tmp/rm-{n}.mp4")),
                JobExport::default(),
            )
            .unwrap();
    }
    let (run, started, release, _overlap) = gated_runner();
    let queue = JobQueue::start_with(&path, run).expect("queue");
    assert_eq!(wait_for(&started, "first job"), 1);

    let running = queue.remove(1).expect_err("running");
    assert!(running.to_string().contains("running"), "{running}");
    let queued = queue.remove(2).expect_err("queued");
    assert!(queued.to_string().contains("queued"), "{queued}");
    let unknown = queue.remove(9).expect_err("unknown");
    assert!(unknown.to_string().contains("not found"), "{unknown}");

    let cancelled = queue.cancel(2).expect("cancel queued");
    assert_eq!(cancelled.state, JobState::Cancelled);
    let removed = queue.remove(2).expect("remove cancelled");
    assert_eq!(removed.id, 2);
    assert!(!store.job_dir(2).exists());
    assert!(queue.get(2).is_err(), "removed jobs are gone");

    release.send(()).unwrap();
    let _ = wait_done(&queue, 1);
    queue.remove(1).expect("remove done");
    assert!(!store.job_dir(1).exists());
}

#[test]
fn prune_removes_terminal_jobs_but_never_running_or_queued() {
    let (dir, path) = seeded();
    let store = JobStore::at(&path);
    let project = Project::load(&path).unwrap();
    for n in 0..2 {
        store
            .create(
                &project,
                1,
                PathBuf::from(format!("/tmp/prune-{n}.mp4")),
                JobExport::default(),
            )
            .unwrap();
    }
    // A directory without a record is not a job: it is skippable, not
    // prunable. A non-numeric name keeps the id high-water mark honest.
    std::fs::create_dir_all(store.dir().join("scratch")).unwrap();

    let (run, started, release, _overlap) = gated_runner();
    let queue = JobQueue::start_with(&path, run).expect("queue");
    assert_eq!(wait_for(&started, "running job"), 1);
    let queued = queue
        .submit(
            &project,
            1,
            dir.path().join("prune-2.mp4"),
            JobExport::default(),
        )
        .expect("submit");
    assert_eq!(queued.id, 3);
    let cancelled = queue.cancel(3).expect("cancel queued");
    assert_eq!(cancelled.state, JobState::Cancelled);
    // A queued cancel is a terminal transition, so it is broadcast (a watcher
    // on another connection must wake), not left in the calling reply only.
    assert!(
        queue.bus.take_buffered().iter().any(|event| matches!(
            event,
            Event::JobChanged {
                id: 3,
                state: JobState::Cancelled,
                ..
            }
        )),
        "the queued cancel is announced on the bus"
    );

    // Only the cancelled (terminal) job is a candidate: #1 is running and
    // #2 is queued, so a keep of zero still spares them.
    assert_eq!(queue.prune(0, None).expect("prune").removed, vec![3]);
    assert!(!store.job_dir(3).exists());
    assert!(store.job_dir(1).exists(), "a running job is kept");
    assert!(store.job_dir(2).exists(), "a queued job is kept");
    assert!(
        store.dir().join("scratch").exists(),
        "an unrelated dir is kept"
    );
    assert!(
        queue
            .prune(0, None)
            .expect("nothing left")
            .removed
            .is_empty()
    );

    // Finish both, then keep the newest terminal job only.
    release.send(()).unwrap();
    assert_eq!(wait_done(&queue, 1).state, JobState::Done);
    assert_eq!(wait_for(&started, "second job"), 2);
    release.send(()).unwrap();
    assert_eq!(wait_done(&queue, 2).state, JobState::Done);
    assert_eq!(queue.prune(1, None).expect("keep newest").removed, vec![1]);
    assert!(!store.job_dir(1).exists());
    assert!(store.job_dir(2).exists());
    // Ids are not recycled after a prune emptied the highest ids.
    let next = store
        .create(
            &project,
            1,
            PathBuf::from("/tmp/prune-next.mp4"),
            JobExport::default(),
        )
        .unwrap();
    assert_eq!(next.id, 4);
}

#[cfg(unix)]
#[test]
fn prune_reports_a_failed_removal_and_still_removes_the_rest() {
    use std::os::unix::fs::PermissionsExt;

    let (_dir, path) = seeded();
    let store = JobStore::at(&path);
    let project = Project::load(&path).unwrap();
    let mut jobs = Vec::new();
    for n in 0..2 {
        let mut job = store
            .create(
                &project,
                1,
                PathBuf::from(format!("/tmp/prune-fail-{n}.mp4")),
                JobExport::default(),
            )
            .unwrap();
        job.state = JobState::Done;
        job.finished_at = Some(10 + n);
        store.update(&job).unwrap();
        jobs.push(job);
    }
    let (run, _started, _release, _overlap) = gated_runner();
    let queue = JobQueue::start_with(&path, run).expect("queue");

    // A directory the process cannot delete stands in for an I/O failure.
    // Running as root can still remove it; then there is nothing to assert.
    let blocked = store.job_dir(jobs[0].id);
    std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o500)).unwrap();
    let report = queue.prune(0, None).expect("prune");
    if report.failed.is_empty() {
        return;
    }
    assert_eq!(report.removed, vec![jobs[1].id]);
    assert_eq!(report.failed.len(), 1);
    assert_eq!(report.failed[0].0, jobs[0].id);
    assert!(!report.failed[0].1.is_empty(), "the reason is reported");
    assert!(blocked.exists(), "a failed removal keeps its directory");
    assert!(!store.job_dir(jobs[1].id).exists());
    std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn startup_sweeps_a_crashed_temp_and_spares_live_work() {
    let (dir, path) = seeded();
    let store = JobStore::at(&path);
    let project = Project::load(&path).unwrap();
    let done = store
        .create(
            &project,
            1,
            dir.path().join("crashed.mp4"),
            JobExport::default(),
        )
        .unwrap();
    let mut done = done;
    done.state = JobState::Done;
    store.update(&done).unwrap();
    let crashed = partial_path(&done.output, done.id);
    std::fs::write(&crashed, b"half a render").unwrap();
    let staged = copy_path(&done.output, done.id);
    std::fs::write(&staged, b"half a copy").unwrap();
    let queued = store
        .create(
            &project,
            1,
            dir.path().join("queued.mp4"),
            JobExport::default(),
        )
        .unwrap();
    let queued_temp = partial_path(&queued.output, queued.id);
    let queued_staged = copy_path(&queued.output, queued.id);
    std::fs::write(&queued_temp, b"not started").unwrap();
    std::fs::write(&queued_staged, b"not started either").unwrap();

    let _queue = JobQueue::start_with(&path, quick_runner()).expect("queue");
    assert!(!crashed.exists(), "a terminal record's temp is swept");
    assert!(!staged.exists(), "a terminal record's staged copy is swept");
    assert!(queued_temp.exists(), "a queued record's temp is kept");
    assert!(
        queued_staged.exists(),
        "a queued record's staged copy is kept"
    );
}

#[test]
fn batch_submit_records_and_prune_is_scoped_to_that_batch() {
    let (dir, path) = seeded();
    let store = JobStore::at(&path);
    let project = Project::load(&path).unwrap();
    let alpha = BatchId::parse("alpha").expect("alpha");
    let beta = BatchId::parse("beta").expect("beta");
    let queue = JobQueue::start_with(&path, quick_runner()).expect("queue");

    let first = queue
        .submit_in_batch(
            &project,
            1,
            dir.path().join("alpha-1.mp4"),
            JobExport::default(),
            Some(alpha.clone()),
        )
        .expect("first batch job");
    let second = queue
        .submit_in_batch(
            &project,
            1,
            dir.path().join("alpha-2.mp4"),
            JobExport::default(),
            Some(alpha.clone()),
        )
        .expect("second batch job");
    let other = queue
        .submit_in_batch(
            &project,
            1,
            dir.path().join("beta-1.mp4"),
            JobExport::default(),
            Some(beta),
        )
        .expect("other batch job");
    let plain = queue
        .submit_in_batch(
            &project,
            1,
            dir.path().join("plain.mp4"),
            JobExport::default(),
            None,
        )
        .expect("ungrouped job");

    assert_eq!(first.batch, Some(alpha.clone()));
    assert_eq!(second.batch, Some(alpha.clone()));
    assert!(other.batch.is_some());
    assert_eq!(plain.batch, None);
    for id in [first.id, second.id, other.id, plain.id] {
        let _ = wait_done(&queue, id);
    }

    let report = queue
        .prune_in_batch(1, None, Some(alpha.clone()))
        .expect("batch prune");
    assert_eq!(
        report.removed,
        vec![first.id],
        "keep counts within only alpha; beta and ungrouped jobs stay"
    );
    assert!(report.failed.is_empty());
    assert!(!store.job_dir(first.id).exists());
    for kept in [second.id, other.id, plain.id] {
        assert!(store.job_dir(kept).exists(), "job #{kept} survives");
    }
}

#[test]
fn get_and_list_read_durable_state_under_queue_lock() {
    let (_dir, path) = seeded();
    let store = JobStore::at(&path);
    let project = Project::load(&path).unwrap();
    let queue = JobQueue::read_only_on(&path, crate::serve::new_bus()).unwrap();

    for (name, use_list) in [("get", false), ("list", true)] {
        let mut job = store
            .create(
                &project,
                1,
                path.with_file_name(format!("{name}.mp4")),
                JobExport::default(),
            )
            .unwrap();
        let id = job.id;
        let guard = queue.lock();
        let (started_tx, started_rx) = mpsc::channel();
        let reader = Arc::clone(&queue);
        let handle = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            if use_list {
                reader
                    .list()
                    .unwrap()
                    .into_iter()
                    .find(|record| record.id == id)
                    .unwrap()
            } else {
                reader.get(id).unwrap()
            }
        });
        wait_for(&started_rx, "reader thread");
        std::thread::sleep(Duration::from_millis(50));
        job.state = JobState::Done;
        job.finished_at = Some(nle_core::jobs::now_secs());
        store.update(&job).unwrap();
        drop(guard);
        let record = handle.join().expect("reader thread");
        assert_eq!(
            record.state,
            JobState::Done,
            "{name} must read durable state only after acquiring the queue lock"
        );
    }
}
