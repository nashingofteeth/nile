use super::*;
use nle_core::{Project, Seconds};
use nle_store::prelude::*;

mod actions;
mod history;
mod jobs;
mod ownership;
mod poison;
mod transport;

fn handler() -> ServeHandler {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("p.json");
    let mut project = Project::new();
    project.fps = Some(Seconds::from_integer(30));
    project.save(&path).expect("save");
    let session = Session::load(&path).expect("load");
    let jobs = JobQueue::start(&path).expect("queue");
    ServeHandler {
        session,
        events: Vec::new(),
        poisoned: None,
        ownership: SessionOwnership::default(),
        bus: jobs.bus(),
        jobs,
        analyzers: AnalyzerAllowlist::default(),
    }
}

#[test]
fn a_failed_load_does_not_recover_the_job_store() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("p.json");
    let mut project = Project::new();
    project.fps = Some(Seconds::from_integer(30));
    project.save(&path).expect("save");
    let store = nle_store::JobStore::at(&path);
    let mut running = store
        .create(
            &project,
            1,
            dir.path().join("out.mp4"),
            nle_core::jobs::JobExport::default(),
        )
        .expect("job");
    running.state = nle_core::jobs::JobState::Running;
    store.update(&running).expect("mark running");

    // A project this build cannot read must fail before the queue starts:
    // recovery would otherwise flip the record to interrupted.
    let mut value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    value["version"] = serde_json::json!(9999);
    std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();

    assert!(build_handler(&path).is_err());
    let after = store.get(running.id).expect("get").expect("record");
    assert_eq!(
        after.state,
        nle_core::jobs::JobState::Running,
        "a failed load must not touch the job store"
    );
}
