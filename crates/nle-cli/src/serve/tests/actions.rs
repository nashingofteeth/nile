use super::super::actions::edit_rpc;
use super::super::sequences::analysis_error;
use super::*;
use nle_core::analysis::AnalysisError;
use nle_core::timeline::{Clip, Gap, Segment, TextSegment};
use nle_core::{Action, Edge, EditError, Project, Seconds, Target, frame_of};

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
        ownership: SessionOwnership::default(),
        bus: jobs.bus(),
        jobs,
        analyzers: crate::serve::AnalyzerAllowlist::default(),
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
    let asset = project
        .add_asset("/media/a.mp4".into(), nle_core::testing::probe_video("10"))
        .expect("asset")
        .0;
    let clip = |id, out: Seconds| {
        Segment::Clip(Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(0),
            asset_out: out,
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    project.timeline.tracks[0].segments = vec![
        Segment::Gap(Gap {
            duration: Seconds::new(1, 2),
        }),
        clip(1, Seconds::new(1, 2)),
        Segment::Gap(Gap {
            duration: Seconds::new(1, 2),
        }),
        clip(2, Seconds::from_integer(1)),
    ];
    project.save(&path).expect("save");
    let session = Session::load(&path).expect("load");
    let jobs = JobQueue::start(&path).expect("queue");
    let mut h = ServeHandler {
        session,
        events: Vec::new(),
        poisoned: None,
        ownership: SessionOwnership::default(),
        bus: jobs.bus(),
        jobs,
        analyzers: crate::serve::AnalyzerAllowlist::default(),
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
            ripple: true,
        },
        Action::DeleteRange {
            track: 0,
            start: 1,
            end: 1,
            ripple: true,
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
fn serve_applies_media_anchor_to_a_sole_extend() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("p.json");
    let mut project = Project::new();
    project.fps = Some(Seconds::from_integer(30));
    let (asset, _) = project
        .add_asset(
            "/media/red.mp4".into(),
            nle_core::testing::probe_video("10"),
        )
        .expect("asset");
    let clip = |id, ain: i64, aout: i64| {
        Segment::Clip(Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(ain),
            asset_out: Seconds::from_integer(aout),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    // [C1 0..3][gap 3..5][C2 5..7], cursor at 5.5 (source 0.5 in C2).
    project.timeline.video_track_mut().unwrap().segments = vec![
        clip(1, 0, 3),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(2),
        }),
        clip(2, 0, 2),
    ];
    project.playhead = Seconds::new(11, 2);
    project.save(&path).expect("save");
    let session = Session::load(&path).expect("load");
    let jobs = JobQueue::start(&path).expect("queue");
    let mut h = ServeHandler {
        session,
        events: Vec::new(),
        poisoned: None,
        ownership: SessionOwnership::default(),
        bus: jobs.bus(),
        jobs,
        analyzers: crate::serve::AnalyzerAllowlist::default(),
    };
    let base = h.session.revision();
    let reply = h
        .apply(
            base,
            &[Action::Extend {
                track: 0,
                target: Target::Clip(1),
                edge: Edge::Out,
                to: 6.0,
                ripple: true,
            }],
            None,
        )
        .expect("the sole extend applies");
    let Reply::Outcome(outcome) = reply else {
        panic!("expected an outcome reply");
    };
    assert_eq!(
        outcome.playhead,
        Some(Seconds::new(17, 2)),
        "the sole Extend follows C2 from 5.5 to 8.5, not the committed target 6"
    );
    assert_eq!(
        h.session.project().playhead,
        Seconds::new(17, 2),
        "the stored cursor moved with the follower"
    );
}

#[test]
fn a_moved_text_anchor_keeps_the_playhead() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("p.json");
    let mut project = Project::new();
    project.fps = Some(Seconds::from_integer(30));
    let (asset, _) = project
        .add_asset(
            "/media/red.mp4".into(),
            nle_core::testing::probe_video("10"),
        )
        .expect("asset");
    let clip = |id, out: i64| {
        Segment::Clip(Clip::new(
            id,
            asset,
            Seconds::from_integer(0),
            Seconds::from_integer(out),
        ))
    };
    // [Clip#1 0..2][Text#3 2..4][Clip#2 4..6], playhead 3.5 inside the text.
    project.timeline.video_track_mut().unwrap().segments = vec![
        clip(1, 2),
        Segment::Text(TextSegment {
            id: 3,
            duration: Seconds::from_integer(2),
            text: "Hello".into(),
            style: Default::default(),
        }),
        clip(2, 2),
    ];
    project.playhead = Seconds::new(7, 2);
    project.save(&path).expect("save");
    let session = Session::load(&path).expect("load");
    let jobs = JobQueue::start(&path).expect("queue");
    let mut h = ServeHandler {
        session,
        events: Vec::new(),
        poisoned: None,
        ownership: SessionOwnership::default(),
        bus: jobs.bus(),
        jobs,
        analyzers: crate::serve::AnalyzerAllowlist::default(),
    };
    let base = h.session.revision();
    let reply = h
        .apply(
            base,
            &[Action::Delete {
                track: 0,
                target: Target::Clip(1),
                ripple: true,
            }],
            None,
        )
        .expect("the ripple delete applies");
    let Reply::Outcome(outcome) = reply else {
        panic!("expected an outcome reply");
    };
    assert_eq!(
        outcome.playhead, None,
        "the playhead did not move, so the reply carries no new position"
    );
    assert_eq!(
        h.session.project().playhead,
        Seconds::new(7, 2),
        "the moved text anchor keeps the stored playhead put"
    );
    assert_eq!(
        Project::load(&path).expect("load").playhead,
        Seconds::new(7, 2),
        "the saved project keeps the playhead put"
    );
}

#[test]
fn serve_extend_undo_restores_the_request_from() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("p.json");
    let mut project = Project::new();
    project.fps = Some(Seconds::from_integer(30));
    let (asset, _) = project
        .add_asset(
            "/media/red.mp4".into(),
            nle_core::testing::probe_video("10"),
        )
        .expect("asset");
    project.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
        1,
        asset,
        Seconds::from_integer(0),
        Seconds::from_integer(2),
    ))];
    project.playhead = Seconds::new(3, 2);
    project.save(&path).expect("save");
    let session = Session::load(&path).expect("load");
    let jobs = JobQueue::start(&path).expect("queue");
    let mut h = ServeHandler {
        session,
        events: Vec::new(),
        poisoned: None,
        ownership: SessionOwnership::default(),
        bus: jobs.bus(),
        jobs,
        analyzers: crate::serve::AnalyzerAllowlist::default(),
    };
    let base = h.session.revision();
    let reply = h
        .apply(
            base,
            &[Action::Extend {
                track: 0,
                target: Target::Clip(1),
                edge: Edge::Out,
                to: 3.0,
                ripple: false,
            }],
            Some(Seconds::new(3, 2)),
        )
        .expect("the extend applies");
    assert!(matches!(reply, Reply::Outcome(_)));
    let revision = h.session.revision();
    let reply = h
        .apply(revision, &[Action::Undo], None)
        .expect("the undo applies");
    let Reply::Outcome(outcome) = reply else {
        panic!("expected an outcome reply");
    };
    assert_eq!(
        outcome.playhead,
        Some(Seconds::new(3, 2)),
        "undo restores the request's from cursor, not the old edge"
    );
    assert_eq!(h.session.project().playhead, Seconds::new(3, 2));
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
