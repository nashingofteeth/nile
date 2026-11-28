use super::*;

// The io commands report usage up front and run one job at a time —
// a finished job lands its summary in the message line.
#[test]
fn io_commands_report_usage_and_run_one_job_at_a_time() {
    let mut app = App::new(asset_project(), temp_project_path("io"));
    assert!(cmd(&mut app, "export").contains("usage"));
    assert!(cmd(&mut app, "detect").contains("usage"));
    assert!(cmd(&mut app, "edl-import").contains("usage"));
    assert!(cmd(&mut app, "otio-import").contains("usage"));

    let tx = start_job(&mut app, "export", false).unwrap();
    assert!(
        cmd(&mut app, "export -o out.mp4").contains("already running"),
        "no second job while one is running"
    );
    tx.send(Ok("✓ out.mp4".to_string())).unwrap();
    poll_job(&mut app, &FakeMpv::new());
    assert_eq!(app.message, "✓ out.mp4");
    assert!(app.job.is_none(), "the job is done");
}

// `:cache prune` is an IO command, not an edit: it validates its
// arguments and never touches the project (so no undo entry).
#[test]
fn cache_prune_reports_usage_and_refuses_bad_arguments() {
    let mut app = App::new(asset_project(), temp_project_path("cache"));
    assert!(cmd(&mut app, "cache").contains("usage"));
    assert!(cmd(&mut app, "cache nope").contains("unknown cache command"));
    assert!(cmd(&mut app, "cache prune --days 0").contains("1 or more"));
    assert!(cmd(&mut app, "cache prune --days soon").contains("1 or more"));
    assert!(cmd(&mut app, "cache prune --week").contains("--week"));
    assert!(!app.project.can_undo(), "pruning is not an edit");
}
