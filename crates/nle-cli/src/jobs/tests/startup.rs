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
