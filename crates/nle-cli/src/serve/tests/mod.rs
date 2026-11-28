use super::*;
use nle_core::{Project, Seconds};

mod actions;
mod jobs;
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
            jobs,
        }
    }
