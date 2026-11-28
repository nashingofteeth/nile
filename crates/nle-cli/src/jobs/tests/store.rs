use super::*;

    #[test]
    fn submit_refuses_an_existing_output_even_without_a_live_job() {
        let (dir, path) = seeded();
        let store = JobStore::at(&path);
        let project = Project::load(&path).unwrap();
        // A finished job's deliverable, plus a file that never was a job.
        let done_output = dir.path().join("done.mp4");
        let mut done = store
            .create(&project, 1, done_output.clone(), JobExport::default())
            .unwrap();
        done.state = JobState::Done;
        store.update(&done).unwrap();
        std::fs::write(&done_output, b"finished render").unwrap();
        let unrelated = dir.path().join("unrelated.mp4");
        std::fs::write(&unrelated, b"not a job").unwrap();
        let queue = JobQueue::start_with(&path, quick_runner()).expect("queue");

        let name = dir.path().file_name().expect("tempdir name");
        let respelled = dir.path().join("..").join(name).join("done.mp4");
        let mut spellings = vec![
            ("finished", done_output.clone()),
            ("respelled", respelled),
            ("unrelated", unrelated.clone()),
        ];
        let render_dir = dir.path().join("render-dir");
        std::fs::create_dir(&render_dir).expect("mkdir");
        spellings.push(("directory", render_dir));
        #[cfg(unix)]
        {
            let linked = dir.path().join("linked.mp4");
            std::os::unix::fs::symlink(&done_output, &linked).expect("symlink file");
            spellings.push(("symlinked file", linked));
            let dangling_abs = dir.path().join("dangling-abs.mp4");
            std::os::unix::fs::symlink(dir.path().join("missing.mp4"), &dangling_abs)
                .expect("dangling absolute symlink");
            spellings.push(("dangling absolute", dangling_abs));
            let dangling_rel = dir.path().join("dangling-rel.mp4");
            std::os::unix::fs::symlink("missing.mp4", &dangling_rel)
                .expect("dangling relative symlink");
            spellings.push(("dangling relative", dangling_rel));
        }
        for (label, output) in spellings {
            let error = queue
                .submit(&project, 1, output, JobExport::default())
                .expect_err(label);
            assert!(matches!(error, QueueError::Invalid(_)), "{label}: {error}");
            assert!(
                error.to_string().contains("already exists"),
                "{label}: {error}"
            );
        }

        assert_eq!(queue.list().unwrap().len(), 1, "no refused submit queued");
        assert_eq!(
            std::fs::read(&done_output).unwrap(),
            b"finished render",
            "the finished deliverable is untouched"
        );
        assert_eq!(std::fs::read(&unrelated).unwrap(), b"not a job");
    }

    #[test]
    fn a_finished_job_output_is_not_claimed_again() {
        let (dir, path) = seeded();
        let output = dir.path().join("finished.mp4");
        let run: Arc<JobRunner> = Arc::new(|_store, job, _cancel, _progress| {
            std::fs::write(&job.output, b"deliverable").expect("write output");
            Ok(None)
        });
        let queue = JobQueue::start_with(&path, run).expect("queue");
        let project = Project::load(&path).unwrap();
        let job = queue
            .submit(&project, 1, output.clone(), JobExport::default())
            .expect("first submit");
        assert_eq!(wait_done(&queue, job.id).state, JobState::Done);
        assert_eq!(std::fs::read(&output).unwrap(), b"deliverable");

        let error = queue
            .submit(&project, 1, output.clone(), JobExport::default())
            .expect_err("the finished output is claimed");
        assert!(matches!(error, QueueError::Invalid(_)), "{error}");
        assert!(error.to_string().contains("already exists"), "{error}");
        assert_eq!(queue.list().unwrap().len(), 1, "no second record");
        assert_eq!(
            std::fs::read(&output).unwrap(),
            b"deliverable",
            "the existing deliverable is untouched"
        );
    }

    #[cfg(unix)]
    #[test]
    fn output_identity_follows_an_existing_symlinked_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("real.mp4");
        let link = dir.path().join("link.mp4");
        std::fs::write(&target, b"render").unwrap();
        std::os::unix::fs::symlink(&target, &link).expect("symlink");

        assert_eq!(output_identity(&link), output_identity(&target));
        assert_eq!(
            output_identity(&dir.path().join("future.mp4")),
            dir.path().canonicalize().unwrap().join("future.mp4"),
            "a missing file keeps the canonical parent plus its name"
        );
    }

