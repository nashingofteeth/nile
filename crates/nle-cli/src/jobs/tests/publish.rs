use super::*;

    #[test]
    fn publish_no_replace_creates_a_new_file_and_never_overwrites() {
        let dir = tempfile::tempdir().expect("tempdir");
        let temp = dir.path().join(".out.job1.mp4");
        let staging = copy_path(&dir.path().join("out.mp4"), 1);
        let output = dir.path().join("out.mp4");
        let cancel = AtomicBool::new(false);
        std::fs::write(&temp, b"render bytes").unwrap();
        publish_no_replace(&temp, &staging, &output, &cancel).expect("publish a fresh output");
        assert_eq!(std::fs::read(&output).unwrap(), b"render bytes");
        assert!(!temp.exists(), "the temp is consumed");
        assert!(!staging.exists(), "the staging path is unused on hard link");

        let next = dir.path().join(".out.job2.mp4");
        let next_staging = copy_path(&output, 2);
        std::fs::write(&next, b"newer render").unwrap();
        let error = publish_no_replace(&next, &next_staging, &output, &cancel)
            .expect_err("existing output");
        let PublishError::Io(error) = error else {
            panic!("an existing output is an I/O refusal, not a cancel");
        };
        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(
            std::fs::read(&output).unwrap(),
            b"render bytes",
            "the existing deliverable is not replaced"
        );
        assert!(!next.exists(), "a refused publish still removes its temp");
        assert!(!next_staging.exists(), "no staging copy is left behind");
    }

    #[test]
    fn the_copy_fallback_refuses_an_existing_output_without_touching_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let temp = dir.path().join(".out.job3.mp4");
        let staging = copy_path(&dir.path().join("out.mp4"), 3);
        let output = dir.path().join("out.mp4");
        std::fs::write(&temp, b"new render").unwrap();
        std::fs::write(&output, b"old render").unwrap();

        let mut never = || false;
        let error =
            copy_no_replace(&temp, &staging, &output, &mut never).expect_err("existing output");
        let PublishError::Io(error) = error else {
            panic!("an existing output is an I/O refusal, not a cancel");
        };
        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(
            std::fs::read(&output).unwrap(),
            b"old render",
            "the existing deliverable is untouched"
        );
        assert!(!staging.exists(), "the staged copy is removed");
    }

    #[test]
    fn the_copy_fallback_removes_the_stage_when_the_source_fails() {
        let dir = tempfile::tempdir().expect("tempdir");
        let output = dir.path().join("out.mp4");
        let staging = copy_path(&output, 4);

        // A missing source fails before the staging file exists.
        let mut never = || false;
        let missing = dir.path().join("missing.mp4");
        let error =
            copy_no_replace(&missing, &staging, &output, &mut never).expect_err("missing source");
        assert!(matches!(error, PublishError::Io(_)));
        assert!(!output.exists());
        assert!(!staging.exists());

        // A directory opens but fails on read, after the stage was created.
        let source = dir.path().join("source-dir");
        std::fs::create_dir(&source).expect("mkdir");
        let error =
            copy_no_replace(&source, &staging, &output, &mut never).expect_err("unreadable source");
        assert!(matches!(error, PublishError::Io(_)), "{error:?}");
        assert!(!output.exists(), "no deliverable from a failed copy");
        assert!(!staging.exists(), "the staged copy is removed");
    }

    #[test]
    fn the_copy_fallback_publishes_complete_bytes_on_success() {
        let dir = tempfile::tempdir().expect("tempdir");
        let temp = dir.path().join(".out.job6.mp4");
        let output = dir.path().join("out.mp4");
        let staging = copy_path(&output, 6);
        std::fs::write(&temp, b"complete render bytes").unwrap();

        let mut never = || false;
        copy_no_replace(&temp, &staging, &output, &mut never).expect("publish the copy");
        assert_eq!(
            std::fs::read(&output).unwrap(),
            b"complete render bytes",
            "the final name holds the complete staged bytes"
        );
        assert!(!staging.exists(), "the staged copy became the output");
        assert!(!temp.exists(), "the source temp is consumed on success");
    }

    #[test]
    fn the_copy_fallback_cancels_after_the_copy_before_the_rename() {
        let dir = tempfile::tempdir().expect("tempdir");
        let temp = dir.path().join(".out.job7.mp4");
        let output = dir.path().join("out.mp4");
        let staging = copy_path(&output, 7);
        std::fs::write(&temp, b"x").unwrap();

        // Two loop checks see the file (one read, then EOF); the post-copy
        // check cancels before the rename, so the commit point is never
        // reached.
        let mut calls = 0;
        let mut cancel_after_copy = || {
            calls += 1;
            calls > 2
        };
        let error = copy_no_replace(&temp, &staging, &output, &mut cancel_after_copy)
            .expect_err("cancelled after the copy");
        assert!(matches!(error, PublishError::Cancelled));
        assert_eq!(calls, 3, "the post-copy check ran");
        assert!(
            !output.exists(),
            "no deliverable after the post-copy cancel"
        );
        assert!(!staging.exists(), "the staged copy is removed");
    }

    #[test]
    fn the_copy_fallback_honours_a_cancel_before_and_during_the_copy() {
        let dir = tempfile::tempdir().expect("tempdir");
        let output = dir.path().join("out.mp4");
        let staging = copy_path(&output, 5);
        let temp = dir.path().join(".out.job5.mp4");
        std::fs::write(&temp, vec![7u8; COPY_CHUNK + 1]).unwrap();

        // Already cancelled before the first chunk.
        let mut before = || true;
        let error =
            copy_no_replace(&temp, &staging, &output, &mut before).expect_err("cancelled before");
        assert!(matches!(error, PublishError::Cancelled));
        assert!(!output.exists());
        assert!(!staging.exists());

        // Cancelled after the first chunk: the copy has started, so this
        // proves the loop checks between bounded reads.
        let mut calls = 0;
        let mut during = || {
            calls += 1;
            calls > 1
        };
        let error =
            copy_no_replace(&temp, &staging, &output, &mut during).expect_err("cancelled during");
        assert!(matches!(error, PublishError::Cancelled));
        assert!(calls >= 2, "the cancel check ran between chunks");
        assert!(!output.exists(), "no deliverable after a cancelled copy");
        assert!(!staging.exists(), "the staged copy is removed");
    }

    #[test]
    fn a_file_that_appears_before_publish_fails_the_job_without_clobbering() {
        let dir = tempfile::tempdir().expect("tempdir");
        let temp = dir.path().join(".out.job9.mp4");
        let output = dir.path().join("out.mp4");
        let staging = copy_path(&output, 9);
        let cancel = AtomicBool::new(false);
        std::fs::write(&temp, b"our render").unwrap();
        // The file appeared after submit, while the render was running.
        std::fs::write(&output, b"late file").unwrap();

        let error =
            publish_job_output(&temp, &staging, &output, &cancel).expect_err("refuse the publish");
        let JobRunError::Failed(reason) = error else {
            panic!("a publish failure must be Failed, not Cancelled");
        };
        assert!(reason.contains("publish"), "{reason}");
        assert!(reason.contains("out.mp4"), "{reason}");
        assert_eq!(
            std::fs::read(&output).unwrap(),
            b"late file",
            "the late file is never replaced"
        );
        assert!(!temp.exists(), "the failed job leaves no temp");
        assert!(!staging.exists(), "the failed job leaves no staged copy");
    }

    #[test]
    fn partial_output_keeps_the_extension_and_is_not_the_deliverable() {
        let out = Path::new("/tmp/show.mp4");
        let temp = partial_path(out, 7);
        assert_eq!(temp, Path::new("/tmp/.show.job7.mp4"));
        assert_ne!(temp, out);
        assert_eq!(
            partial_path(Path::new("/tmp/noext"), 2).extension(),
            Some("mp4".as_ref())
        );
    }

    #[test]
    fn progress_counts_output_frames() {
        let mut project = Project::new();
        project.fps = Some(Seconds::from_integer(30));
        project.timeline.video_track_mut().unwrap().segments =
            vec![nle_core::timeline::Segment::Gap(nle_core::timeline::Gap {
                duration: Seconds::new(5, 2),
            })];
        assert_eq!(total_frames(&project), 75);
        project.fps = None;
        assert_eq!(total_frames(&project), 0);
    }
