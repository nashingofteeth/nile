use super::super::transport::ConnectionHandler;
use super::*;
use nle_core::{Action, Project, Seconds, TrackKind};
use nle_protocol::{Call, Event, Reply};
use std::sync::{Arc, Mutex};
use std::thread;

#[test]
fn a_save_failure_poisons_mutations() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("p.json");
    Project::new().save(&path).expect("save");
    let session = Session::load(&path).expect("load");
    let jobs = JobQueue::start(&path).expect("queue");
    // The project save succeeds, then the history sidecar save fails: block
    // the state directory itself after load (its stamp still reads as absent).
    let state = nle_store::state::state_dir(&path);
    std::fs::create_dir_all(state.parent().expect(".nile root")).expect("create .nile");
    std::fs::write(&state, b"not a directory").expect("block state dir");
    let mut handler = ServeHandler {
        session,
        events: Vec::new(),
        poisoned: None,
        ownership: SessionOwnership::default(),
        bus: jobs.bus(),
        jobs,
        analyzers: crate::serve::AnalyzerAllowlist::default(),
    };

    let error = handler
        .apply(
            0,
            &[Action::TrackAdd {
                kind: nle_core::TrackKind::Audio,
            }],
            None,
        )
        .expect_err("the save must fail");
    assert_eq!(error.code, nle_protocol::INTERNAL_ERROR);
    assert!(handler.poisoned.is_some(), "mutations are poisoned");

    let error = handler
        .apply(
            1,
            &[Action::TrackAdd {
                kind: nle_core::TrackKind::Audio,
            }],
            None,
        )
        .expect_err("poisoned");
    assert_eq!(error.code, nle_protocol::INTERNAL_ERROR);
    assert!(error.message.contains("read-only"), "{}", error.message);

    assert!(matches!(
        handler.handle(&Call::ProjectShow),
        Ok(Reply::Project(_))
    ));
    let Reply::Hello(hello) = handler.handle(&Call::Hello).expect("hello is a read") else {
        panic!("expected hello");
    };
    assert!(
        hello.read_only.is_some(),
        "the saved failure is visible before the next write: {hello:?}"
    );
}

/// A panicking handler poisons the shared mutex, but a later connection
/// must still read: only writes become unavailable. The test-only handler
/// applies a real batch through the session under the same guard
/// `ConnectionHandler::handle` takes, skips `save_or_poison`, and panics
/// while still holding it — the interrupted-batch state the latch exists
/// for. The applied project travels to this thread over a channel first,
/// so a failed mutation cannot pass on the deliberate panic alone.
#[cfg(unix)]
#[test]
fn a_panicked_handler_leaves_reads_available() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("p.json");
    let mut project = Project::new();
    project.fps = Some(Seconds::from_integer(30));
    project.save(&path).expect("save");
    let session = Session::load(&path).expect("load");
    let jobs = JobQueue::start(&path).expect("queue");
    let shared = Arc::new(Mutex::new(ServeHandler {
        session,
        events: Vec::new(),
        poisoned: None,
        ownership: SessionOwnership::default(),
        bus: jobs.bus(),
        jobs,
        analyzers: crate::serve::AnalyzerAllowlist::default(),
    }));

    let (applied_tx, applied_rx) = std::sync::mpsc::channel();
    let panicking = Arc::clone(&shared);
    // The `-> ()` return type keeps `join()` a plain `Result<(), _>`: a
    // body that only panics would infer `!`, making `Ok` uninhabited and
    // `let Err(..) = join() else` an irrefutable pattern (clippy
    // `irrefutable_let_patterns` under `-D warnings`).
    let thread = thread::spawn(move || -> () {
        let mut handler = panicking.lock().expect("unpoisoned");
        let batch = handler
            .session
            .apply_actions(
                &[Action::TrackAdd {
                    kind: TrackKind::Audio,
                }],
                0.0,
            )
            .expect("the batch applies");
        assert!(batch.outcome.changed, "the edit mutated the model");
        // The panicked call would have queued this before unwinding.
        handler.events.push(Event::ProjectChanged { revision: 1 });
        applied_tx
            .send(handler.session.project().clone())
            .expect("send the unsaved project");
        panic!("test handler panicked while holding the lock");
    });
    let Err(payload) = thread.join() else {
        panic!("the test handler must panic");
    };
    assert_eq!(
        payload.downcast_ref::<&str>(),
        Some(&"test handler panicked while holding the lock"),
        "the deliberate panic, not a setup failure"
    );
    let applied = applied_rx.recv().expect("the edit was applied");
    assert_eq!(
        applied.revision, 1,
        "the in-memory edit never reached the project file"
    );
    assert_eq!(
        applied.active_sequence().timeline.tracks.len(),
        2,
        "the applied batch added an audio track"
    );

    // A later connection recovers the value and keeps reading.
    let mut reads = ConnectionHandler {
        shared: Arc::clone(&shared),
        events: Vec::new(),
        client: 1,
    };
    assert!(matches!(reads.handle(&Call::Hello), Ok(Reply::Hello(_))));
    assert!(
        reads.take_events().is_empty(),
        "the panicked call's queued events are dropped"
    );
    let Reply::Project(shown) = reads.handle(&Call::ProjectShow).expect("project.show") else {
        panic!("expected a project");
    };
    assert_eq!(
        shown.revision, 1,
        "reads reflect the interrupted, unsaved edit"
    );
    assert_eq!(shown.active_sequence().timeline.tracks.len(), 2);
    assert!(shared.lock().is_ok(), "the mutex poison was cleared");

    // The latched flag, not the mutex, refuses the next mutation.
    let refused = reads
        .handle(&Call::ActionApply {
            base_revision: shown.revision,
            actions: vec![Action::TrackAdd {
                kind: TrackKind::Audio,
            }],
            from: None,
        })
        .expect_err("a mutation after a panic is refused");
    assert_eq!(refused.code, nle_protocol::INTERNAL_ERROR);
    assert_eq!(
        refused.message,
        "internal error: server is read-only after a failure: a connection handler panicked"
    );

    // A submit snapshots project data too, so it is gated as well.
    let refused = reads
        .handle(&Call::JobSubmit {
            base_revision: shown.revision,
            output: dir.path().join("out.mp4"),
            sequence: shown.active_id(),
            export: nle_core::jobs::JobExport::default(),
            batch: None,
        })
        .expect_err("a job submit after a panic is refused");
    assert_eq!(refused.code, nle_protocol::INTERNAL_ERROR);
    assert!(refused.message.contains("read-only"), "{}", refused.message);
    assert!(
        shared
            .lock()
            .expect("still usable")
            .jobs
            .list()
            .expect("list jobs")
            .is_empty(),
        "the refused submit took no snapshot"
    );
    assert!(
        shared.lock().expect("still usable").poisoned.is_some(),
        "the read-only latch survives the cleared mutex poison"
    );
}

/// `get_or_insert_with` keeps the first failure: a save error latched
/// before the panic still names the save, not the generic panic text.
#[cfg(unix)]
#[test]
fn a_handler_panic_keeps_an_earlier_save_failure_reason() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("p.json");
    Project::new().save(&path).expect("save");
    let session = Session::load(&path).expect("load");
    let jobs = JobQueue::start(&path).expect("queue");
    let shared = Arc::new(Mutex::new(ServeHandler {
        session,
        events: Vec::new(),
        poisoned: Some("save failed: disk full".into()),
        ownership: SessionOwnership::default(),
        bus: jobs.bus(),
        jobs,
        analyzers: crate::serve::AnalyzerAllowlist::default(),
    }));

    let panicking = Arc::clone(&shared);
    let thread = thread::spawn(move || {
        let _guard = panicking.lock().expect("unpoisoned");
        panic!("test handler panicked while holding the lock");
    });
    assert!(thread.join().is_err(), "the test handler panicked");

    let mut reads = ConnectionHandler {
        shared: Arc::clone(&shared),
        events: Vec::new(),
        client: 1,
    };
    assert!(matches!(reads.handle(&Call::Hello), Ok(Reply::Hello(_))));
    assert_eq!(
        shared.lock().expect("still usable").poisoned.as_deref(),
        Some("save failed: disk full"),
        "the earlier save failure is the reason reads report"
    );
}
