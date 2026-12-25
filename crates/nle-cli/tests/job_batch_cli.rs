//! Fake-socket integration tests for `nile job cancel/prune --batch`:
//! tolerate jobs that finish before the cancel lands, and name batch-scoped
//! partial failures in the output and exit status.

#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use nle_core::jobs::{BatchId, JOB_VERSION, JobExport, JobProgress, JobRecord, JobState};
use serde_json::{Value, json};

fn job_record(id: u64, state: JobState, batch: &str) -> JobRecord {
    JobRecord {
        version: JOB_VERSION,
        id,
        batch: Some(BatchId::parse(batch).expect("batch")),
        state,
        revision: 7,
        sequence: 1,
        output: PathBuf::from(format!("/tmp/job-{id}.mp4")),
        export: JobExport::default(),
        created_at: 1,
        started_at: None,
        finished_at: None,
        progress: JobProgress::default(),
        report: None,
        error: None,
        snapshot: PathBuf::from("project.json"),
    }
}

fn job_value(id: u64, state: JobState, batch: &str) -> Value {
    serde_json::to_value(job_record(id, state, batch)).expect("job JSON")
}

type Reply = Result<Value, (i64, String)>;

/// Run the real binary against a one-connection fake NDJSON server bound at
/// the project's socket path, returning the CLI output and all requests.
fn run_with_fake(
    project: &Path,
    socket: &Path,
    args: &[&str],
    handler: impl Fn(&Value) -> Reply + Send + 'static,
) -> (Output, Vec<Value>) {
    let listener = UnixListener::bind(socket).expect("bind fake socket");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&requests);
    let server = thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept client");
        let read = stream.try_clone().expect("clone socket");
        let mut reader = BufReader::new(read);
        let mut writer = stream;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).expect("read request") == 0 {
                break;
            }
            if line.trim().is_empty() {
                continue;
            }
            let request: Value = serde_json::from_str(&line).expect("request JSON");
            recorded.lock().expect("requests").push(request.clone());
            let id = request.get("id").cloned().unwrap_or(Value::Null);
            let response = match handler(&request) {
                Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
                Err((code, message)) => {
                    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
                }
            };
            writeln!(writer, "{response}").expect("write response");
            writer.flush().expect("flush response");
        }
    });
    let output = Command::new(env!("CARGO_BIN_EXE_nile"))
        .args(["--project", project.to_str().expect("project path")])
        .args(args)
        .output()
        .expect("run nile");
    server.join().expect("fake server thread");
    let requests = Arc::try_unwrap(requests)
        .expect("server released requests")
        .into_inner()
        .expect("requests mutex");
    (output, requests)
}

fn sandbox() -> (tempfile::TempDir, PathBuf, PathBuf) {
    // A long per-user temp root can overflow `sun_path` once the project's
    // `.nile/project-<file>/session.sock` is appended; `/tmp` keeps it short.
    let dir = tempfile::Builder::new()
        .prefix("nj")
        .tempdir_in("/tmp")
        .expect("tempdir");
    let project = dir.path().join("p.json");
    std::fs::write(&project, b"{}\n").expect("project file");
    let socket = nle_store::state::session_socket_path(&project);
    std::fs::create_dir_all(socket.parent().expect("socket parent")).expect("state dir");
    (dir, project, socket)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn job_cancel_batch_tolerates_a_job_that_finished_before_cancel() {
    let (_dir, project, socket) = sandbox();
    let finishing = Arc::new(AtomicUsize::new(0));
    let attempts = Arc::clone(&finishing);
    let (output, requests) = run_with_fake(
        &project,
        &socket,
        &["job", "cancel", "--batch", "review"],
        move |request| match request["method"].as_str().expect("method") {
            "job.list" => Ok(json!({
                "revision": 7,
                "jobs": [
                    job_value(1, JobState::Queued, "review"),
                    job_value(2, JobState::Queued, "review"),
                    job_value(3, JobState::Queued, "review"),
                    job_value(4, JobState::Queued, "other"),
                ]
            })),
            "job.cancel" => match request["params"]["id"].as_u64().expect("id") {
                1 => Ok(json!(job_record(1, JobState::Cancelled, "review"))),
                2 => Err((-32602, "job #2 is already done".to_string())),
                3 => {
                    if attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                        Err((-32602, "job #3 is finishing; try again".to_string()))
                    } else {
                        Ok(json!(job_record(3, JobState::Cancelled, "review")))
                    }
                }
                other => panic!("unexpected cancel id {other}"),
            },
            method => panic!("unexpected method {method}"),
        },
    );
    let stdout = text(&output.stdout);
    let stderr = text(&output.stderr);
    assert!(output.status.success(), "{stdout}{stderr}");
    assert!(
        stdout.contains("cancelling #1 cancelled (batch review)"),
        "{stdout}"
    );
    assert!(
        stdout.contains("cancelling #3 cancelled (batch review)"),
        "{stdout}"
    );
    assert!(!stdout.contains("could not cancel"), "{stdout}");
    assert!(stderr.is_empty(), "{stderr}");
    let methods: Vec<&str> = requests
        .iter()
        .map(|r| r["method"].as_str().expect("method"))
        .collect();
    assert_eq!(
        methods,
        [
            "job.list",
            "job.cancel",
            "job.cancel",
            "job.cancel",
            "job.cancel"
        ]
    );
    let cancelled: Vec<u64> = requests[1..]
        .iter()
        .map(|r| r["params"]["id"].as_u64().expect("cancel id"))
        .collect();
    assert_eq!(
        cancelled,
        [1, 2, 3, 3],
        "only the batch's live jobs are targeted; finishing retries once"
    );
}

#[test]
fn job_cancel_batch_names_a_partial_failure() {
    let (_dir, project, socket) = sandbox();
    let (output, _requests) = run_with_fake(
        &project,
        &socket,
        &["job", "cancel", "--batch", "review"],
        |request| match request["method"].as_str().expect("method") {
            "job.list" => Ok(json!({
                "revision": 7,
                "jobs": [
                    job_value(1, JobState::Queued, "review"),
                    job_value(2, JobState::Queued, "review"),
                ]
            })),
            "job.cancel" => match request["params"]["id"].as_u64().expect("id") {
                1 => Ok(json!(job_record(1, JobState::Cancelled, "review"))),
                2 => Err((-32602, "permission denied".to_string())),
                other => panic!("unexpected cancel id {other}"),
            },
            method => panic!("unexpected method {method}"),
        },
    );
    let stdout = text(&output.stdout);
    let stderr = text(&output.stderr);
    assert!(!output.status.success(), "{stdout}{stderr}");
    assert!(stdout.contains("#1"), "{stdout}");
    assert!(
        stdout.contains("could not cancel #2 in batch review"),
        "{stdout}"
    );
    assert!(
        stderr.contains("batch review: 1 job(s) could not be cancelled"),
        "{stderr}"
    );
}

#[test]
fn job_prune_batch_names_removed_and_failed_jobs() {
    let (_dir, project, socket) = sandbox();
    let (output, requests) = run_with_fake(
        &project,
        &socket,
        &["job", "prune", "--batch", "review", "--keep", "0"],
        |request| match request["method"].as_str().expect("method") {
            "job.prune" => Ok(json!({
                "removed": [4],
                "failed": [{"id": 5, "error": "permission denied"}]
            })),
            method => panic!("unexpected method {method}"),
        },
    );
    let stdout = text(&output.stdout);
    let stderr = text(&output.stderr);
    assert!(!output.status.success(), "{stdout}{stderr}");
    assert!(
        stdout.contains("pruned 1 job(s) in batch review: #4"),
        "{stdout}"
    );
    assert!(
        stdout.contains("could not prune #5 in batch review: permission denied"),
        "{stdout}"
    );
    assert!(
        stderr.contains("batch review: 1 job(s) could not be pruned"),
        "{stderr}"
    );
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["params"]["batch"], "review");
    assert_eq!(requests[0]["params"]["keep"], 0);
}
