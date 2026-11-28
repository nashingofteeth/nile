use super::*;
use super::super::actions::edit_rpc;
use super::super::sequences::analysis_error;
use nle_core::analysis::AnalysisError;
use nle_core::{Action, EditError, Project, Seconds, frame_of};

    #[test]
    fn a_stale_base_revision_is_a_conflict() {
        let h = handler();
        let error = h.check_revision(9).expect_err("stale");
        assert_eq!(error.code, nle_protocol::REVISION_CONFLICT);
    }

    #[test]
    fn analysis_store_failures_are_internal_not_the_callers_fault() {
        let invalid = analysis_error(AnalysisError::Invalid("bad word".to_string()));
        assert_eq!(invalid.code, nle_protocol::INVALID_PARAMS);
        assert!(invalid.message.contains("bad word"));

        let io = analysis_error(AnalysisError::Io(std::io::Error::other("read-only")));
        assert_eq!(io.code, nle_protocol::INTERNAL_ERROR);
    }

    #[test]
    fn frames_convert_with_the_project_rate() {
        let h = handler();
        assert_eq!(h.frame_seconds(30).unwrap(), Seconds::from_integer(1));
        assert_eq!(h.frame_seconds(15).unwrap(), Seconds::new(1, 2));
    }

    #[test]
    fn an_unrepresentable_playhead_frame_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("p.json");
        let mut project = Project::new();
        project.fps = Some(Seconds::new(i64::MAX, 86400));
        project.save(&path).expect("save");
        let session = Session::load(&path).expect("load");
        let jobs = JobQueue::start(&path).expect("queue");
        let h = ServeHandler {
            session,
            events: Vec::new(),
            poisoned: None,
            jobs,
        };
        assert_eq!(h.frame_seconds(1).unwrap(), Seconds::new(86400, i64::MAX));
        let error = h.frame_seconds(i64::MAX - 1).expect_err("unrepresentable");
        assert!(error.message.contains("not representable"), "{error:?}");
    }

    #[test]
    fn a_batch_playhead_at_an_extreme_rate_lands_on_a_representable_bound() {
        use nle_core::timeline::{Gap, Segment};

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("p.json");
        let mut project = Project::new();
        project.fps = Some(Seconds::new(i64::MAX, 86400));
        project.timeline.tracks[0].segments = vec![
            Segment::Gap(Gap {
                duration: Seconds::new(1, 2),
            }),
            Segment::Gap(Gap {
                duration: Seconds::new(1, 2),
            }),
            Segment::Gap(Gap {
                duration: Seconds::new(1, 2),
            }),
            Segment::Gap(Gap {
                duration: Seconds::from_integer(1),
            }),
        ];
        project.save(&path).expect("save");
        let session = Session::load(&path).expect("load");
        let jobs = JobQueue::start(&path).expect("queue");
        let mut h = ServeHandler {
            session,
            events: Vec::new(),
            poisoned: None,
            jobs,
        };
        let base = h.session.revision();
        // The first delete folds the two half-second neighbours into one
        // second; the second deletes the trailing gap and its playhead is 1 s,
        // whose frame is not representable at this rate. Before the fix
        // `apply` returned an internal error after the session had changed.
        let frame = frame_of(h.session.project().fps.as_ref(), 1.0);
        assert!(
            h.frame_seconds(frame).is_err(),
            "the test must exercise the unrepresentable playhead"
        );
        let actions = [
            Action::DeleteRange {
                track: 0,
                start: 1,
                end: 1,
            },
            Action::DeleteRange {
                track: 0,
                start: 1,
                end: 1,
            },
        ];
        let reply = h
            .apply(base, &actions, Some(Seconds::from_integer(1)))
            .expect("the batch applies and replies");
        let Reply::Outcome(outcome) = reply else {
            panic!("expected an outcome reply");
        };
        let revision = h.session.revision();
        assert_eq!(
            outcome.revision, revision,
            "the reply revision is the model's"
        );
        assert!(revision > base, "the model changed and was saved");
        assert!(outcome.changed);
        assert_eq!(
            h.session.project().timeline.tracks[0].segments.len(),
            1,
            "both range deletes landed"
        );
        let playhead = outcome.playhead.expect("a batch reports its playhead");
        assert_eq!(
            h.session.project().playhead,
            playhead,
            "the reply and the model agree"
        );
        assert!(
            playhead <= h.session.project().last_frame(),
            "the fallback stays inside the timeline"
        );
        let loaded = Project::load(&path).expect("the saved project loads");
        assert_eq!(loaded.revision, revision);
        assert_eq!(loaded.playhead, playhead);
    }

    #[test]
    fn nothing_to_undo_is_an_invalid_request() {
        assert_eq!(
            edit_rpc(EditError::NothingToUndo).code,
            nle_protocol::INVALID_REQUEST
        );
        assert_eq!(
            edit_rpc(EditError::NoClip).code,
            nle_protocol::INVALID_PARAMS
        );
    }
