use super::*;

#[test]
fn startup_announces_only_this_runs_interruptions() {
    let (_dir, path) = seeded();
    let store = JobStore::at(&path);
    let project = Project::load(&path).unwrap();
    let historical = store
        .create(
            &project,
            1,
            PathBuf::from("/tmp/old.mp4"),
            JobExport::default(),
        )
        .unwrap();
    let mut historical = historical;
    historical.state = JobState::Interrupted;
    historical.error = Some("an older crash".into());
    store.update(&historical).unwrap();
    let running = store
        .create(
            &project,
            1,
            PathBuf::from("/tmp/now.mp4"),
            JobExport::default(),
        )
        .unwrap();
    let mut running = running;
    running.state = JobState::Running;
    store.update(&running).unwrap();

    let queue = JobQueue::start_with(&path, quick_runner()).expect("queue");
    let events = queue.bus.take_buffered();
    let changed: Vec<u64> = events
        .iter()
        .filter_map(|event| match event {
            Event::JobChanged {
                id,
                state: JobState::Interrupted,
                ..
            } => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(changed, vec![running.id], "historical rows are not news");
}

#[test]
fn startup_skips_a_corrupt_record_and_runs_the_rest() {
    let (_dir, path) = seeded();
    let store = JobStore::at(&path);
    let project = Project::load(&path).unwrap();
    let good = store
        .create(
            &project,
            1,
            PathBuf::from("/tmp/good.mp4"),
            JobExport::default(),
        )
        .unwrap();
    let corrupt = store
        .create(
            &project,
            1,
            PathBuf::from("/tmp/bad.mp4"),
            JobExport::default(),
        )
        .unwrap();
    std::fs::write(store.job_dir(corrupt.id).join("job.json"), "{ nope").unwrap();

    let queue = JobQueue::start_with(&path, quick_runner()).expect("queue");
    let done = wait_done(&queue, good.id);
    assert_eq!(done.state, JobState::Done);
    assert!(store.job_dir(corrupt.id).exists(), "kept for inspection");
    assert!(queue.get(corrupt.id).is_err());
}

#[test]
fn a_cancelled_executor_leaves_no_deliverable_or_temp() {
    let (_dir, path) = seeded();
    let store = JobStore::at(&path);
    let mut project = Project::load(&path).unwrap();
    project.video = Some(nle_core::VideoSettings {
        width: 320,
        height: 180,
    });
    project.timeline.video_track_mut().unwrap().segments =
        vec![nle_core::timeline::Segment::Gap(nle_core::timeline::Gap {
            duration: Seconds::from_integer(1),
        })];
    let out = path.with_file_name("cancelled.mp4");
    let job = store
        .create(&project, 1, out.clone(), JobExport::default())
        .unwrap();
    let cancel = AtomicBool::new(true);
    let mut progress = |_done: u64, _total: u64| {};
    let result = run_export_job(&store, &job, &cancel, &mut progress);
    assert!(matches!(result, Err(JobRunError::Cancelled)));
    assert!(!out.exists(), "no output after a cancel");
    assert!(!partial_path(&out, job.id).exists(), "no temp left behind");
    assert!(
        !copy_path(&out, job.id).exists(),
        "no staged copy left behind"
    );
}

#[cfg(unix)]
#[test]
fn failed_job_writes_do_not_emit_unpersisted_events() {
    use std::os::unix::fs::PermissionsExt;

    let (_dir, path) = seeded();
    let store = JobStore::at(&path);
    let project = Project::load(&path).unwrap();
    let queued = store
        .create(
            &project,
            1,
            path.with_file_name("out.mp4"),
            JobExport::default(),
        )
        .unwrap();
    let job_dir = store.job_dir(queued.id);
    std::fs::write(job_dir.join("project.json"), b"corrupt snapshot").unwrap();
    let original = std::fs::metadata(&job_dir).unwrap().permissions();
    std::fs::set_permissions(&job_dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    let blocked = std::fs::write(job_dir.join("probe"), b"x").is_err();
    if !blocked {
        std::fs::set_permissions(&job_dir, original).unwrap();
        return;
    }
    let queue = JobQueue::read_only_on(&path, crate::serve::new_bus()).unwrap();
    let next = queue.begin_next();
    let after_begin = queue.bus.take_buffered();
    queue.finish(queued.clone(), 0, Ok(None));
    let after_finish = queue.bus.take_buffered();
    let durable = store.get(queued.id).unwrap().unwrap();
    std::fs::set_permissions(&job_dir, original).unwrap();

    assert!(next.is_none());
    assert!(
        after_begin.is_empty(),
        "a queued failure whose write failed emits nothing: {after_begin:?}"
    );
    assert!(
        after_finish.is_empty(),
        "a terminal finish whose write failed emits nothing: {after_finish:?}"
    );
    assert_eq!(
        durable.state,
        JobState::Queued,
        "durable state is unchanged"
    );
}

#[cfg(unix)]
#[test]
fn a_failed_finish_write_does_not_orphan_the_running_record() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, path) = seeded();
    let store = JobStore::at(&path);
    let project = Project::load(&path).unwrap();
    let mut job = store
        .create(
            &project,
            1,
            path.with_file_name("out.mp4"),
            JobExport::default(),
        )
        .unwrap();
    job.state = JobState::Running;
    store.update(&job).unwrap();
    let queue = JobQueue::read_only_on(&path, crate::serve::new_bus()).unwrap();
    queue.state.lock().unwrap().active = Some(super::super::queue::ActiveJob {
        id: job.id,
        cancel: Arc::new(AtomicBool::new(false)),
        progress: job.progress,
    });
    let dir = store.job_dir(job.id);
    let original = std::fs::metadata(&dir).unwrap().permissions();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    if std::fs::write(dir.join("probe"), b"x").is_ok() {
        std::fs::set_permissions(&dir, original).unwrap();
        return;
    }
    queue.finish(job.clone(), 0, Ok(None));
    assert_eq!(
        queue.get(job.id).unwrap().state,
        JobState::Done,
        "readers see the completed state, not an orphan running record"
    );
    std::fs::set_permissions(&dir, original).unwrap();
    // The dispatcher retries the pending write on its next wake.
    assert!(queue.begin_next().is_none());
    assert_eq!(store.get(job.id).unwrap().unwrap().state, JobState::Done);
}

#[cfg(unix)]
#[test]
fn a_failed_mark_running_still_attempts_the_next_queued_job() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, path) = seeded();
    let store = JobStore::at(&path);
    let project = Project::load(&path).unwrap();
    let first = store
        .create(
            &project,
            1,
            path.with_file_name("one.mp4"),
            JobExport::default(),
        )
        .unwrap();
    let second = store
        .create(
            &project,
            1,
            path.with_file_name("two.mp4"),
            JobExport::default(),
        )
        .unwrap();
    let dir = store.job_dir(first.id);
    let original = std::fs::metadata(&dir).unwrap().permissions();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    if std::fs::write(dir.join("probe"), b"x").is_ok() {
        std::fs::set_permissions(&dir, original).unwrap();
        return;
    }
    let queue = JobQueue::read_only_on(&path, crate::serve::new_bus()).unwrap();
    let next = queue.begin_next();
    std::fs::set_permissions(&dir, original).unwrap();
    let (job, _, _) = next.expect("the healthy second queued job starts");
    assert_eq!(job.id, second.id, "the failed first job is skipped");
}

#[cfg(unix)]
#[test]
fn pruned_pending_finish_is_not_resurrected() {
    use std::os::unix::fs::PermissionsExt;

    let (_dir, path) = seeded();
    let store = JobStore::at(&path);
    let project = Project::load(&path).unwrap();
    let mut job = store
        .create(
            &project,
            1,
            path.with_file_name("pruned-pending.mp4"),
            JobExport::default(),
        )
        .unwrap();
    job.state = JobState::Running;
    store.update(&job).unwrap();
    let queue = JobQueue::read_only_on(&path, crate::serve::new_bus()).unwrap();
    queue.state.lock().unwrap().active = Some(super::super::queue::ActiveJob {
        id: job.id,
        cancel: Arc::new(AtomicBool::new(false)),
        progress: job.progress,
    });
    let dir = store.job_dir(job.id);
    let original = std::fs::metadata(&dir).unwrap().permissions();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    if std::fs::write(dir.join("probe"), b"x").is_ok() {
        std::fs::set_permissions(&dir, original).unwrap();
        return;
    }
    queue.finish(
        job.clone(),
        0,
        Err(JobRunError::Failed("render failed".into())),
    );
    assert_eq!(
        queue.get(job.id).unwrap().state,
        JobState::Failed,
        "the pending finish is visible before prune"
    );
    assert!(
        queue.bus.take_buffered().is_empty(),
        "the failed finish write emits nothing"
    );
    std::fs::set_permissions(&dir, original).unwrap();

    let report = queue.prune(0, None).expect("prune");
    assert_eq!(report.removed, vec![job.id]);
    assert!(
        queue.state.lock().unwrap().pending_finish.is_empty(),
        "pruning the overlayed job clears the pending finish"
    );
    assert!(!store.job_dir(job.id).exists(), "the pruned job is gone");
    assert!(queue.begin_next().is_none());
    assert!(
        !store.job_dir(job.id).exists(),
        "the deferred finish write must not recreate the pruned job"
    );
    assert!(
        store.get(job.id).unwrap().is_none(),
        "no record reappears after prune"
    );
    assert!(
        queue.bus.take_buffered().is_empty(),
        "no JobChanged event for the pruned job"
    );
}

#[cfg(unix)]
#[test]
fn finished_write_failure_does_not_block_output_resubmit() {
    use std::os::unix::fs::PermissionsExt;

    let (_dir, path) = seeded();
    let store = JobStore::at(&path);
    let project = Project::load(&path).unwrap();
    let output = path.with_file_name("same-output.mp4");
    let mut job = store
        .create(&project, 1, output.clone(), JobExport::default())
        .unwrap();
    job.state = JobState::Running;
    store.update(&job).unwrap();
    let queue = JobQueue::read_only_on(&path, crate::serve::new_bus()).unwrap();
    queue.state.lock().unwrap().active = Some(super::super::queue::ActiveJob {
        id: job.id,
        cancel: Arc::new(AtomicBool::new(false)),
        progress: job.progress,
    });
    let dir = store.job_dir(job.id);
    let original = std::fs::metadata(&dir).unwrap().permissions();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    if std::fs::write(dir.join("probe"), b"x").is_ok() {
        std::fs::set_permissions(&dir, original).unwrap();
        return;
    }
    queue.finish(
        job.clone(),
        0,
        Err(JobRunError::Failed("render failed".into())),
    );
    std::fs::set_permissions(&dir, original).unwrap();
    assert_eq!(
        queue
            .state
            .lock()
            .unwrap()
            .pending_finish
            .get(&job.id)
            .map(|pending| pending.state),
        Some(JobState::Failed)
    );

    let cancel = queue
        .cancel(job.id)
        .expect_err("a terminal pending job refuses cancel");
    assert!(matches!(cancel, QueueError::Invalid(_)), "{cancel:?}");
    assert!(cancel.to_string().contains("already failed"), "{cancel}");

    let resubmitted = queue
        .submit(&project, 1, output.clone(), JobExport::default())
        .expect("the finished job does not own its output path any more");
    assert_ne!(resubmitted.id, job.id);
    assert_eq!(resubmitted.state, JobState::Queued);
    assert_eq!(resubmitted.output, output);
}

#[cfg(unix)]
#[test]
fn failed_pending_finish_retry_does_not_block_next_queued_job() {
    use std::os::unix::fs::PermissionsExt;

    let (_dir, path) = seeded();
    let store = JobStore::at(&path);
    let project = Project::load(&path).unwrap();
    let mut first = store
        .create(
            &project,
            1,
            path.with_file_name("first.mp4"),
            JobExport::default(),
        )
        .unwrap();
    let second = store
        .create(
            &project,
            1,
            path.with_file_name("second.mp4"),
            JobExport::default(),
        )
        .unwrap();
    first.state = JobState::Running;
    store.update(&first).unwrap();
    let queue = JobQueue::read_only_on(&path, crate::serve::new_bus()).unwrap();
    queue.state.lock().unwrap().active = Some(super::super::queue::ActiveJob {
        id: first.id,
        cancel: Arc::new(AtomicBool::new(false)),
        progress: first.progress,
    });
    let dir = store.job_dir(first.id);
    let original = std::fs::metadata(&dir).unwrap().permissions();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    if std::fs::write(dir.join("probe"), b"x").is_ok() {
        std::fs::set_permissions(&dir, original).unwrap();
        return;
    }
    queue.finish(
        first.clone(),
        0,
        Err(JobRunError::Failed("render failed".into())),
    );

    let (started, _, _) = queue
        .begin_next()
        .expect("the healthy queued job starts while the pending retry still fails");
    assert_eq!(started.id, second.id);
    assert_eq!(started.state, JobState::Running);
    assert_eq!(
        queue
            .state
            .lock()
            .unwrap()
            .pending_finish
            .get(&first.id)
            .map(|pending| pending.id),
        Some(first.id),
        "the failed pending finish is kept for a later retry"
    );
    assert_eq!(
        store.get(first.id).unwrap().unwrap().state,
        JobState::Running,
        "the retry has not persisted yet"
    );
    let events = queue.bus.take_buffered();
    assert!(
        events.iter().any(|event| matches!(
            event,
            Event::JobProgress {
                id,
                state: JobState::Running,
                ..
            } if *id == second.id
        )),
        "the started job emits progress: {events:?}"
    );
    assert!(
        !events.iter().any(|event| matches!(
            event,
            Event::JobChanged { id, .. } if *id == first.id
        )),
        "the failed pending retry emits no terminal event: {events:?}"
    );

    std::fs::set_permissions(&dir, original).unwrap();
    assert!(queue.lock().active.is_some(), "the second job is active");
    assert!(
        queue.begin_next().is_none(),
        "the active second job blocks a third start"
    );
    assert!(
        queue.state.lock().unwrap().pending_finish.is_empty(),
        "the next wake persists and clears the pending finish"
    );
    assert_eq!(
        store.get(first.id).unwrap().unwrap().state,
        JobState::Failed,
        "the retried finish is now durable"
    );
    let events = queue.bus.take_buffered();
    assert!(
        events.iter().any(|event| matches!(
            event,
            Event::JobChanged {
                id,
                state: JobState::Failed,
                ..
            } if *id == first.id
        )),
        "the persisted retry is announced: {events:?}"
    );
}

#[cfg(unix)]
#[test]
fn second_failed_finish_preserves_both_pending_records() {
    use std::os::unix::fs::PermissionsExt;

    let (_dir, path) = seeded();
    let store = JobStore::at(&path);
    let project = Project::load(&path).unwrap();
    let mut first = store
        .create(
            &project,
            1,
            path.with_file_name("first.mp4"),
            JobExport::default(),
        )
        .unwrap();
    let second = store
        .create(
            &project,
            1,
            path.with_file_name("second.mp4"),
            JobExport::default(),
        )
        .unwrap();
    first.state = JobState::Running;
    store.update(&first).unwrap();
    let queue = JobQueue::read_only_on(&path, crate::serve::new_bus()).unwrap();
    queue.state.lock().unwrap().active = Some(super::super::queue::ActiveJob {
        id: first.id,
        cancel: Arc::new(AtomicBool::new(false)),
        progress: first.progress,
    });
    let first_dir = store.job_dir(first.id);
    let first_original = std::fs::metadata(&first_dir).unwrap().permissions();
    std::fs::set_permissions(&first_dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    if std::fs::write(first_dir.join("probe"), b"x").is_ok() {
        std::fs::set_permissions(&first_dir, first_original).unwrap();
        return;
    }
    queue.finish(
        first.clone(),
        0,
        Err(JobRunError::Failed("first failed".into())),
    );

    let (started, _, _) = queue
        .begin_next()
        .expect("the second queued job starts while the first retry still fails");
    assert_eq!(started.id, second.id);
    let start_events = queue.bus.take_buffered();
    assert!(
        start_events.iter().all(|event| matches!(
            event,
            Event::JobProgress { id, .. } if *id == second.id
        )),
        "only the started job is announced: {start_events:?}"
    );

    let second_dir = store.job_dir(second.id);
    let second_original = std::fs::metadata(&second_dir).unwrap().permissions();
    std::fs::set_permissions(&second_dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    if std::fs::write(second_dir.join("probe"), b"x").is_ok() {
        std::fs::set_permissions(&second_dir, second_original).unwrap();
        std::fs::set_permissions(&first_dir, first_original).unwrap();
        return;
    }
    queue.finish(
        started.clone(),
        0,
        Err(JobRunError::Failed("second failed".into())),
    );
    assert!(
        queue.bus.take_buffered().is_empty(),
        "the failed second finish emits nothing"
    );
    assert_eq!(
        queue
            .lock()
            .pending_finish
            .keys()
            .copied()
            .collect::<Vec<_>>(),
        vec![first.id, second.id],
        "both failed finishes stay pending in deterministic id order"
    );
    for job in [&first, &started] {
        assert_eq!(queue.get(job.id).unwrap().state, JobState::Failed);
    }
    let listed: Vec<(u64, JobState)> = queue
        .list()
        .unwrap()
        .into_iter()
        .map(|job| (job.id, job.state))
        .collect();
    assert!(listed.contains(&(first.id, JobState::Failed)), "{listed:?}");
    assert!(
        listed.contains(&(second.id, JobState::Failed)),
        "{listed:?}"
    );
    assert_eq!(
        store.get(first.id).unwrap().unwrap().state,
        JobState::Running
    );
    assert_eq!(
        store.get(second.id).unwrap().unwrap().state,
        JobState::Running
    );

    // A retry that still fails keeps both pending records intact.
    assert!(queue.begin_next().is_none());
    assert!(
        queue.bus.take_buffered().is_empty(),
        "failed retries emit nothing"
    );
    assert_eq!(
        queue
            .lock()
            .pending_finish
            .keys()
            .copied()
            .collect::<Vec<_>>(),
        vec![first.id, second.id]
    );
    for job in [&first, &started] {
        assert_eq!(queue.get(job.id).unwrap().state, JobState::Failed);
    }

    std::fs::set_permissions(&first_dir, first_original).unwrap();
    std::fs::set_permissions(&second_dir, second_original).unwrap();
    assert!(queue.begin_next().is_none());
    assert!(
        queue.lock().pending_finish.is_empty(),
        "the successful retry persists and clears both pending records"
    );
    assert_eq!(
        store.get(first.id).unwrap().unwrap().state,
        JobState::Failed
    );
    assert_eq!(
        store.get(second.id).unwrap().unwrap().state,
        JobState::Failed
    );
    let events = queue.bus.take_buffered();
    let changed: Vec<u64> = events
        .iter()
        .filter_map(|event| match event {
            Event::JobChanged {
                id,
                state: JobState::Failed,
                ..
            } => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(
        changed,
        vec![first.id, second.id],
        "retried finishes are announced in id order: {events:?}"
    );
}

#[cfg(unix)]
#[test]
fn a_cancelled_normalize_job_does_not_wait_for_measurement() {
    use nle_core::timeline::{Clip, Segment};
    use nle_core::{AudioSettings, Seconds, VideoSettings};
    use std::time::{Duration, Instant};

    let (dir, path) = seeded();
    let fifo = dir.path().join("blocked-measure.mp4");
    let status = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("run mkfifo");
    assert!(status.success(), "mkfifo {fifo:?} failed");

    // A FIFO blocks ffmpeg's measurement open forever until it is cancelled
    // (or a writer appears): the test fails rather than hangs if the cancel
    // flag is ignored.
    let store = JobStore::at(&path);
    let mut project = Project::load(&path).unwrap();
    project.video = Some(VideoSettings {
        width: 320,
        height: 180,
    });
    project.audio = AudioSettings {
        normalize: true,
        ..AudioSettings::default()
    };
    let probe = nle_core::testing::Probe::new()
        .duration("120")
        .audio()
        .stereo_layout()
        .build();
    let (asset, _) = project.add_asset(fifo.clone(), probe).expect("asset");
    project.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
        1,
        asset,
        Seconds::from_integer(0),
        Seconds::from_integer(120),
    ))];
    let out = dir.path().join("normalize-job.mp4");
    let job = store
        .create(&project, 1, out.clone(), JobExport::default())
        .unwrap();

    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&cancel);
    let worker_job = job.clone();
    let worker_store = JobStore::at(&path);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut progress = |_done: u64, _total: u64| {};
        let result = run_export_job(&worker_store, &worker_job, &worker_cancel, &mut progress);
        let _ = tx.send(result);
    });
    std::thread::sleep(Duration::from_millis(150));
    let started = Instant::now();
    cancel.store(true, Ordering::Relaxed);
    let result = match rx.recv_timeout(Duration::from_secs(5)) {
        Ok(result) => result,
        Err(_) => {
            // Unblock the stalled measurement before failing so a regression
            // does not leak an ffmpeg child or a worker thread.
            let _ = std::fs::OpenOptions::new().write(true).open(&fifo);
            panic!("cancelled normalize job waited for measurement");
        }
    };
    assert!(matches!(result, Err(JobRunError::Cancelled)), "{result:?}");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "cancel did not interrupt measurement promptly: {:?}",
        started.elapsed()
    );
    assert!(!partial_path(&out, job.id).exists(), "no temp left behind");
    assert!(!out.exists(), "no deliverable after cancel");
}

#[test]
fn a_panicking_renderer_leaves_no_render_temp() {
    let (dir, path) = seeded();
    let store = JobStore::at(&path);
    let project = Project::load(&path).unwrap();
    let out = dir.path().join("panicked.mp4");
    let job = store
        .create(&project, 1, out.clone(), JobExport::default())
        .unwrap();
    let run: Arc<JobRunner> = Arc::new(|_store, job, _cancel, _progress| {
        let temp = partial_path(&job.output, job.id);
        std::fs::write(&temp, b"partial render").expect("write render temp");
        panic!("renderer panicked after creating its temp");
    });
    let queue = JobQueue::start_with(&path, run).expect("queue");
    let failed = wait_done(&queue, job.id);
    assert_eq!(failed.state, JobState::Failed);
    assert!(
        failed
            .error
            .as_deref()
            .is_some_and(|error| error.contains("panicked")),
        "{failed:?}"
    );
    assert!(
        !partial_path(&out, job.id).exists(),
        "a panicking renderer leaves no hidden temp"
    );
    assert!(!copy_path(&out, job.id).exists(), "no staging copy left");
}
