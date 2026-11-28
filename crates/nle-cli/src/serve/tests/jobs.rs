use super::*;
use nle_core::Project;

    fn handler_with_runner(
        run: std::sync::Arc<crate::jobs::JobRunner>,
    ) -> (tempfile::TempDir, ServeHandler) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("p.json");
        let mut project = Project::new();
        project.fps = Some(Seconds::from_integer(30));
        project.save(&path).expect("save");
        let session = Session::load(&path).expect("load");
        let jobs = JobQueue::start_with(&path, run).expect("queue");
        let handler = ServeHandler {
            session,
            events: Vec::new(),
            poisoned: None,
            jobs,
        };
        (dir, handler)
    }

    fn quick_runner() -> std::sync::Arc<crate::jobs::JobRunner> {
        std::sync::Arc::new(|_store, _job, _cancel, _progress| Ok(None))
    }

    fn wait_done(handler: &ServeHandler, id: u64) -> nle_core::JobRecord {
        for _ in 0..200 {
            let job = handler.jobs.get(id).expect("get");
            if job.state.is_terminal() {
                return job;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("job #{id} never reached a terminal state");
    }

    #[test]
    fn a_job_submit_snapshots_the_project_and_reports_progress() {
        let (dir, mut handler) = handler_with_runner(quick_runner());
        let output = dir.path().join("out.mp4");
        let revision = handler.session.revision();
        let active = handler.session.project().active_id();
        let reply = handler
            .job_submit(
                revision,
                &output,
                active,
                nle_core::jobs::JobExport::default(),
            )
            .expect("submit");
        let Reply::Job(queued) = reply else {
            panic!("expected a job");
        };
        assert_eq!(queued.state, nle_core::JobState::Queued);
        assert_eq!(queued.revision, revision);
        let store = nle_core::JobStore::at(handler.session.path());
        let snapshot = store.load_snapshot(&queued).expect("snapshot");
        assert_eq!(snapshot.revision, revision);
        assert_eq!(snapshot.active_id(), active);

        let done = wait_done(&handler, queued.id);
        assert_eq!(done.state, nle_core::JobState::Done);
        let events = handler.take_events();
        assert!(
            events.iter().any(|event| matches!(
                event,
                Event::JobChanged {
                    id,
                    state: nle_core::JobState::Done,
                    ..
                } if *id == queued.id
            )),
            "the terminal event is emitted: {events:?}"
        );

        let Reply::Jobs(list) = handler.job_list().expect("list") else {
            panic!("expected jobs");
        };
        assert_eq!(list.jobs.len(), 1);
        assert_eq!(list.jobs[0].id, queued.id);
    }

    #[test]
    fn job_submit_is_compare_and_swap_and_needs_an_absolute_output() {
        let (dir, mut handler) = handler_with_runner(quick_runner());
        let error = handler
            .job_submit(
                handler.session.revision() + 1,
                &dir.path().join("out.mp4"),
                1,
                nle_core::jobs::JobExport::default(),
            )
            .expect_err("stale revision");
        assert_eq!(error.code, nle_protocol::REVISION_CONFLICT);

        let error = handler
            .job_submit(
                handler.session.revision(),
                Path::new("relative.mp4"),
                1,
                nle_core::jobs::JobExport::default(),
            )
            .expect_err("relative output");
        assert_eq!(error.code, nle_protocol::INVALID_PARAMS);
        assert!(error.message.contains("absolute"));
    }

    #[test]
    fn job_submit_refuses_an_output_a_live_job_already_targets() {
        let (run, started, release) = gated_runner();
        let (dir, mut handler) = handler_with_runner(run);
        let out_dir = dir.path().join("out");
        let output = out_dir.join("same.mp4");
        let revision = handler.session.revision();
        let active = handler.session.project().active_id();
        let Reply::Job(first) = handler
            .job_submit(
                revision,
                &output,
                active,
                nle_core::jobs::JobExport::default(),
            )
            .expect("first submit")
        else {
            panic!("expected a job");
        };
        assert_eq!(
            started
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("first job started"),
            first.id
        );

        // The client-side plan cannot see another batch's live job; the queue
        // refuses the shared path while its owner is non-terminal. The
        // comparison is canonical, not lexical: `..` and a symlinked parent
        // are the same deliverable.
        let respelled = out_dir.join("..").join("out").join("same.mp4");
        let linked_dir = dir.path().join("linked");
        std::os::unix::fs::symlink(&out_dir, &linked_dir).expect("symlink");
        let linked = linked_dir.join("same.mp4");
        for (label, path) in [
            ("literal", output.clone()),
            ("respelled", respelled),
            ("symlinked", linked),
        ] {
            let error = handler
                .job_submit(
                    revision,
                    &path,
                    active,
                    nle_core::jobs::JobExport::default(),
                )
                .expect_err(label);
            assert_eq!(error.code, nle_protocol::INVALID_PARAMS, "{label}");
            assert!(
                error.message.contains(&format!("job #{}", first.id)),
                "{label}: {}",
                error.message
            );
        }
        let Reply::Jobs(list) = handler.job_list().expect("list") else {
            panic!("expected jobs");
        };
        assert_eq!(list.jobs.len(), 1, "the refused submits left no records");
        assert_eq!(list.jobs[0].id, first.id);

        release.send(()).unwrap();
        assert_eq!(
            wait_done(&handler, first.id).state,
            nle_core::JobState::Done
        );
    }

    #[test]
    fn job_submit_names_a_live_job_that_already_published() {
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let release_rx = std::sync::Arc::new(std::sync::Mutex::new(release_rx));
        let run: std::sync::Arc<crate::jobs::JobRunner> =
            std::sync::Arc::new(move |_store, job, _cancel, _progress| {
                // Publish early, then keep the record non-terminal: the
                // live-owner scan must run before the existing-file check.
                std::fs::write(&job.output, b"published").expect("write output");
                let _ = started_tx.send(job.id);
                let rx = release_rx.lock().unwrap();
                let _ = rx.recv_timeout(std::time::Duration::from_secs(5));
                Ok(None)
            });
        let (dir, mut handler) = handler_with_runner(run);
        let output = dir.path().join("published.mp4");
        let revision = handler.session.revision();
        let active = handler.session.project().active_id();
        let Reply::Job(first) = handler
            .job_submit(
                revision,
                &output,
                active,
                nle_core::jobs::JobExport::default(),
            )
            .expect("submit")
        else {
            panic!("expected a job");
        };
        assert_eq!(
            started_rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("job started"),
            first.id
        );
        assert!(output.exists(), "the running job already published");

        let error = handler
            .job_submit(
                revision,
                &output,
                active,
                nle_core::jobs::JobExport::default(),
            )
            .expect_err("the live job owns the path");
        assert_eq!(error.code, nle_protocol::INVALID_PARAMS);
        assert!(
            error.message.contains(&format!("job #{}", first.id)),
            "the live owner is named, not just the file: {}",
            error.message
        );
        assert!(
            !error.message.contains("already exists"),
            "guard order: live owner before the existing path: {}",
            error.message
        );

        release_tx.send(()).unwrap();
        assert_eq!(
            wait_done(&handler, first.id).state,
            nle_core::JobState::Done
        );
    }

    #[test]
    fn unknown_job_ids_are_invalid_params() {
        let (_dir, handler) = handler_with_runner(quick_runner());
        let error = handler.job_get(99).expect_err("unknown");
        assert_eq!(error.code, nle_protocol::INVALID_PARAMS);
        assert!(error.message.contains("not found"));
        let error = handler.job_cancel(99).expect_err("unknown");
        assert_eq!(error.code, nle_protocol::INVALID_PARAMS);
        let error = handler.job_remove(99).expect_err("unknown");
        assert_eq!(error.code, nle_protocol::INVALID_PARAMS);
    }

    #[test]
    fn removing_a_terminal_job_deletes_it_and_refuses_a_queued_one() {
        let (dir, mut handler) = handler_with_runner(quick_runner());
        let output = dir.path().join("remove.mp4");
        let created = handler
            .job_submit(
                handler.session.revision(),
                &output,
                handler.session.project().active_id(),
                nle_core::jobs::JobExport::default(),
            )
            .expect("submit");
        let Reply::Job(job) = created else {
            panic!("expected a job");
        };
        let done = wait_done(&handler, job.id);
        assert!(done.state.is_terminal());
        let Reply::Job(removed) = handler.job_remove(job.id).expect("remove") else {
            panic!("expected a job");
        };
        assert_eq!(removed.id, job.id);
        let store = nle_core::JobStore::at(handler.session.path());
        assert!(!store.job_dir(job.id).exists());
        assert!(handler.jobs.get(job.id).is_err(), "the record is gone");
    }

    /// A runner that blocks until the test releases it, so one job is live
    /// while others queue behind it.
    fn gated_runner() -> (
        std::sync::Arc<crate::jobs::JobRunner>,
        std::sync::mpsc::Receiver<u64>,
        std::sync::mpsc::Sender<()>,
    ) {
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let release_rx = std::sync::Arc::new(std::sync::Mutex::new(release_rx));
        let run: std::sync::Arc<crate::jobs::JobRunner> =
            std::sync::Arc::new(move |_store, job, _cancel, _progress| {
                let _ = started_tx.send(job.id);
                let rx = release_rx.lock().unwrap();
                let _ = rx.recv_timeout(std::time::Duration::from_secs(5));
                Ok(None)
            });
        (run, started_rx, release_tx)
    }

    #[test]
    fn job_prune_removes_terminal_jobs_and_spares_live_ones() {
        let (run, started, release) = gated_runner();
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("p.json");
        let mut project = Project::new();
        project.fps = Some(Seconds::from_integer(30));
        project.save(&path).expect("save");
        let session = Session::load(&path).expect("load");
        let jobs = JobQueue::start_with(&path, run).expect("queue");
        let mut handler = ServeHandler {
            session,
            events: Vec::new(),
            poisoned: None,
            jobs,
        };
        let store = nle_core::JobStore::at(handler.session.path());

        let submit = |handler: &mut ServeHandler, name: &str| {
            let Reply::Job(job) = handler
                .job_submit(
                    handler.session.revision(),
                    &dir.path().join(name),
                    handler.session.project().active_id(),
                    nle_core::jobs::JobExport::default(),
                )
                .expect("submit")
            else {
                panic!("expected a job");
            };
            job
        };
        let running = submit(&mut handler, "running.mp4");
        assert_eq!(
            started
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("job started"),
            running.id
        );
        let queued = submit(&mut handler, "queued.mp4");
        let cancelled = submit(&mut handler, "cancelled.mp4");
        handler.job_cancel(cancelled.id).expect("cancel queued");
        let _ = handler.take_events();

        // Zero keep still spares the running and queued jobs; only the
        // cancelled terminal job goes.
        let Reply::Pruned(reply) = handler.job_prune(0, None).expect("prune") else {
            panic!("expected a prune reply");
        };
        assert_eq!(reply.removed, vec![cancelled.id]);
        assert!(reply.failed.is_empty());
        assert!(!store.job_dir(cancelled.id).exists());
        assert!(store.job_dir(running.id).exists());
        assert!(store.job_dir(queued.id).exists());
        assert!(
            handler.take_events().is_empty(),
            "the pruned job's events are dropped"
        );

        // Finish both live jobs, then keep only the newest.
        release.send(()).unwrap();
        assert_eq!(
            wait_done(&handler, running.id).state,
            nle_core::JobState::Done
        );
        assert_eq!(
            started
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("second job started"),
            queued.id
        );
        release.send(()).unwrap();
        assert_eq!(
            wait_done(&handler, queued.id).state,
            nle_core::JobState::Done
        );
        let Reply::Pruned(reply) = handler.job_prune(1, None).expect("prune again") else {
            panic!("expected a prune reply");
        };
        assert_eq!(reply.removed, vec![running.id]);
        assert!(!store.job_dir(running.id).exists());
        assert!(store.job_dir(queued.id).exists());

        // The wire shape: a successful `job.prune` call carries the reply.
        assert!(matches!(
            handler.handle(&Call::JobPrune {
                keep: 1,
                older_than_days: None
            }),
            Ok(Reply::Pruned(_))
        ));
    }

