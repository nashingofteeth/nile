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
        let events = queue.take_events();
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

