//! `nile serve` job lifecycle: CAS submits, snapshots, CLI submission and
//! pruning. The protocol crate covers envelopes; these tests drive the real
//! process, queue and renders.

mod common;

use common::rpc::call;
use common::{P, Sandbox};
use serde_json::{Value, json};

#[test]
fn job_submit_renders_the_snapshot_and_retains_the_report() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();

    let hello = {
        let mut client = serve.client();
        client.hello().expect("hello")
    };
    let output = sandbox.file("job-out.mp4");
    let job = {
        let mut client = serve.client();
        client
            .submit_job(
                hello.revision,
                output.clone(),
                1,
                nle_core::jobs::JobExport {
                    preset: nle_core::ExportPreset::Balanced,
                    crf: Some(30),
                    encoder_preset: None,
                },
                None,
            )
            .expect("submit")
    };
    assert_eq!(job.state, nle_core::JobState::Queued);
    assert_eq!(job.revision, hello.revision, "the snapshot's revision");

    // The export is a real ffmpeg run on a worker. Poll the durable record
    // until it leaves the queue; progress events may arrive in between and are
    // buffered by the typed client.
    let mut done = job.clone();
    for _ in 0..600 {
        if done.state.is_terminal() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
        done = {
            let mut client = serve.client();
            client.job(job.id).expect("job.get")
        };
    }
    assert_eq!(done.state, nle_core::JobState::Done, "{done:?}");
    assert_eq!(done.revision, hello.revision);
    assert!(output.exists(), "the deliverable exists");
    let report = done.report.expect("a retained report");
    assert!(report.exists(), "report {}", report.display());
    let report: Value =
        serde_json::from_str(&std::fs::read_to_string(&report).expect("read report"))
            .expect("report JSON");
    assert_eq!(report["revision"], hello.revision);
    assert_eq!(report["sequence"], 1);

    // The list and get agree, and an unknown id is invalid params.
    let list = {
        let mut client = serve.client();
        client.jobs().expect("job.list")
    };
    assert_eq!(list.jobs.len(), 1);
    assert_eq!(list.jobs[0].id, job.id);
    let missing = call(&mut serve, 99, "job.get", Some(json!({"id": 99})));
    assert_eq!(missing["error"]["code"], -32602);

    // A finished job's deliverable is not claimed again: the submit refuses
    // the path the queue no longer has a live owner for.
    let again = call(
        &mut serve,
        98,
        "job.submit",
        Some(json!({
            "base_revision": hello.revision,
            "output": output.display().to_string(),
            "sequence": 1
        })),
    );
    assert_eq!(again["error"]["code"], -32602, "{again}");
    assert!(
        again["error"]["message"]
            .as_str()
            .unwrap()
            .contains("already exists"),
        "{again}"
    );
    let list = {
        let mut client = serve.client();
        client.jobs().expect("job.list")
    };
    assert_eq!(list.jobs.len(), 1, "the refused submit queued nothing");

    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn job_submit_refuses_an_output_file_that_already_exists() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");
    let output = sandbox.file("existing.mp4");
    std::fs::write(&output, b"an older render").expect("write the old render");

    let refused = call(
        &mut serve,
        2,
        "job.submit",
        Some(json!({
            "base_revision": revision,
            "output": output.display().to_string(),
            "sequence": 1
        })),
    );
    assert_eq!(refused["error"]["code"], -32602, "{refused}");
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap()
            .contains("already exists"),
        "{refused}"
    );

    let list = call(&mut serve, 3, "job.list", None);
    assert!(
        list["result"]["jobs"].as_array().unwrap().is_empty(),
        "the refusal queued no record: {list}"
    );
    assert_eq!(
        std::fs::read(&output).expect("read"),
        b"an older render",
        "the existing file is untouched"
    );
    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn job_submit_cas_refuses_a_stale_revision() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");
    let out = sandbox.file("stale.mp4").display().to_string();
    let stale = call(
        &mut serve,
        2,
        "job.submit",
        Some(json!({
            "base_revision": revision.saturating_sub(1),
            "output": out,
            "sequence": 1
        })),
    );
    assert_eq!(stale["error"]["code"], -32001);
    let list = call(&mut serve, 3, "job.list", None);
    assert!(list["result"]["jobs"].as_array().unwrap().is_empty());
    assert!(serve.finish().success(), "serve exits cleanly");
}

#[cfg(unix)]
#[test]
fn job_cli_submits_and_lists_through_the_socket() {
    use std::io::BufReader;
    use std::os::unix::net::UnixStream;
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    struct Guard(Option<Child>);
    impl Drop for Guard {
        fn drop(&mut self) {
            if let Some(mut child) = self.0.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    let sandbox = Sandbox::new();
    sandbox.base();
    let socket = nle_store::state::session_socket_path(&sandbox.file(P));
    let server = Guard(Some(
        Command::new(env!("CARGO_BIN_EXE_nile"))
            .current_dir(sandbox.path())
            .args(["--project", P, "serve"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn nile serve"),
    ));
    let deadline = Instant::now() + Duration::from_secs(5);
    while UnixStream::connect(&socket).is_err() {
        assert!(
            Instant::now() < deadline,
            "server never bound {}",
            socket.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    let out = sandbox.file("cli-job.mp4");
    let before = {
        let stream = UnixStream::connect(&socket).expect("connect");
        let write = stream.try_clone().expect("clone");
        let mut client = nle_protocol::Client::new(BufReader::new(stream), write);
        client.hello().expect("hello").revision
    };
    let submit = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args([
            "--project",
            P,
            "job",
            "submit",
            "-o",
            &out.display().to_string(),
            "--preset",
            "balanced",
            "--crf",
            "30",
            "--batch",
            "solo-1",
        ])
        .output()
        .expect("job submit");
    assert!(submit.status.success(), "{submit:?}");
    let stdout = String::from_utf8_lossy(&submit.stdout);
    assert!(stdout.contains("queued job #1"), "{stdout}");

    let list = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args(["--project", P, "job", "ls"])
        .output()
        .expect("job ls");
    assert!(list.status.success(), "{list:?}");
    let stdout = String::from_utf8_lossy(&list.stdout);
    assert!(stdout.contains("#1"), "{stdout}");
    assert!(stdout.contains("batch solo-1"), "{stdout}");

    let show = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args(["--project", P, "job", "show", "99"])
        .output()
        .expect("job show");
    assert!(!show.status.success(), "an unknown id is refused");
    let stderr = String::from_utf8_lossy(&show.stderr);
    assert!(stderr.contains("not found"), "{stderr}");

    // Wait for the real render, then remove the terminal record.
    let mut state = nle_core::JobState::Queued;
    for _ in 0..600 {
        let job = {
            let stream = UnixStream::connect(&socket).expect("connect");
            let write = stream.try_clone().expect("clone");
            let mut client = nle_protocol::Client::new(BufReader::new(stream), write);
            client.job(1).expect("job.get")
        };
        state = job.state;
        if state.is_terminal() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(state.is_terminal(), "job finished: {state:?}");
    let rm = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args(["--project", P, "job", "rm", "1"])
        .output()
        .expect("job rm");
    assert!(rm.status.success(), "{rm:?}");
    let stdout = String::from_utf8_lossy(&rm.stdout);
    assert!(stdout.contains("removed #1"), "{stdout}");
    let gone = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args(["--project", P, "job", "show", "1"])
        .output()
        .expect("job show after rm");
    assert!(!gone.status.success(), "the removed id is gone");
    assert!(
        String::from_utf8_lossy(&gone.stderr).contains("not found"),
        "{gone:?}"
    );

    // Submit is a snapshot: the live project was not touched.
    let hello = {
        let stream = UnixStream::connect(&socket).expect("connect");
        let write = stream.try_clone().expect("clone");
        let mut client = nle_protocol::Client::new(BufReader::new(stream), write);
        client.hello().expect("hello")
    };
    assert_eq!(hello.revision, before, "no model write from a job submit");
    let _ = BufReader::new(UnixStream::connect(&socket).expect("second connect"));
    drop(server);
}

#[cfg(unix)]
#[test]
fn job_prune_keeps_the_newest_and_deletes_the_rest_through_the_cli() {
    use std::io::BufReader;
    use std::os::unix::net::UnixStream;
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    struct Guard(Option<Child>);
    impl Drop for Guard {
        fn drop(&mut self) {
            if let Some(mut child) = self.0.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    let sandbox = Sandbox::new();
    sandbox.base();

    // `--keep` is not optional: a count-less prune would be a surprise.
    let missing_keep = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args(["--project", P, "job", "prune"])
        .output()
        .expect("job prune without --keep");
    assert!(!missing_keep.status.success(), "{missing_keep:?}");

    let socket = nle_store::state::session_socket_path(&sandbox.file(P));
    let server = Guard(Some(
        Command::new(env!("CARGO_BIN_EXE_nile"))
            .current_dir(sandbox.path())
            .args(["--project", P, "serve"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn nile serve"),
    ));
    let deadline = Instant::now() + Duration::from_secs(5);
    while UnixStream::connect(&socket).is_err() {
        assert!(
            Instant::now() < deadline,
            "server never bound {}",
            socket.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    let out = sandbox.file("prune-job.mp4");
    let submit = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args([
            "--project",
            P,
            "job",
            "submit",
            "-o",
            &out.display().to_string(),
            "--preset",
            "preview",
            "--crf",
            "30",
        ])
        .output()
        .expect("job submit");
    assert!(submit.status.success(), "{submit:?}");

    // Pruning only needs a terminal record; the render itself is covered by
    // `job_submit_renders_the_snapshot_and_retains_the_report`. Cancelling
    // makes it terminal without waiting on ffmpeg, so this test cannot time
    // out behind a slow machine. The active-job branch normally returns
    // success; retry only for the worker-owned publish window ("finishing"),
    // and treat "already done" (the render won) as terminal too.
    for _ in 0..100 {
        let cancel = Command::new(env!("CARGO_BIN_EXE_nile"))
            .current_dir(sandbox.path())
            .args(["--project", P, "job", "cancel", "1"])
            .output()
            .expect("job cancel");
        if cancel.status.success() {
            break;
        }
        let stderr = String::from_utf8_lossy(&cancel.stderr);
        if !stderr.contains("finishing") {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    // The worker owns the final transition (a running cancel returns
    // `running`), so poll briefly for the terminal record.
    let mut state = nle_core::JobState::Queued;
    for _ in 0..200 {
        let job = {
            let stream = UnixStream::connect(&socket).expect("connect");
            let write = stream.try_clone().expect("clone");
            let mut client = nle_protocol::Client::new(BufReader::new(stream), write);
            client.job(1).expect("job.get")
        };
        state = job.state;
        if state.is_terminal() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(state.is_terminal(), "job finished: {state:?}");

    // The newest terminal job survives `--keep 1`.
    let kept = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args(["--project", P, "job", "prune", "--keep", "1"])
        .output()
        .expect("job prune keep 1");
    assert!(kept.status.success(), "{kept:?}");
    assert!(
        String::from_utf8_lossy(&kept.stdout).contains("nothing to prune"),
        "{kept:?}"
    );

    // Keeping none removes the terminal record and its snapshot, and names it.
    let pruned = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args(["--project", P, "job", "prune", "--keep", "0"])
        .output()
        .expect("job prune keep 0");
    assert!(pruned.status.success(), "{pruned:?}");
    let stdout = String::from_utf8_lossy(&pruned.stdout);
    assert!(stdout.contains("pruned 1 job(s): #1"), "{stdout}");
    let job_dir = nle_store::state::jobs_dir(&sandbox.file(P)).join("1");
    assert!(!job_dir.exists(), "the job directory is gone");

    let gone = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args(["--project", P, "job", "show", "1"])
        .output()
        .expect("job show after prune");
    assert!(!gone.status.success(), "the pruned id is gone");
    assert!(
        String::from_utf8_lossy(&gone.stderr).contains("not found"),
        "{gone:?}"
    );

    drop(server);
}

#[cfg(unix)]
#[test]
fn job_batch_queues_one_export_per_sequence_through_the_cli() {
    use std::io::BufReader;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixStream;
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    struct Guard(Option<Child>);
    impl Drop for Guard {
        fn drop(&mut self) {
            if let Some(mut child) = self.0.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    let sandbox = Sandbox::new();
    sandbox.base();
    let socket = nle_store::state::session_socket_path(&sandbox.file(P));
    let server = Guard(Some(
        Command::new(env!("CARGO_BIN_EXE_nile"))
            .current_dir(sandbox.path())
            .args(["--project", P, "serve"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn nile serve"),
    ));
    let deadline = Instant::now() + Duration::from_secs(5);
    while UnixStream::connect(&socket).is_err() {
        assert!(
            Instant::now() < deadline,
            "server never bound {}",
            socket.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    let connect = || {
        let stream = UnixStream::connect(&socket).expect("connect");
        let write = stream.try_clone().expect("clone");
        nle_protocol::Client::new(BufReader::new(stream), write)
    };

    // A derived second sequence: both have material, so each job is a real
    // (cancellable) render rather than an empty-timeline edge case.
    {
        let mut client = connect();
        let revision = client.hello().expect("hello").revision;
        let derived = client
            .derive_sequence(revision, 1, "Second", None, None)
            .expect("derive");
        assert_eq!(derived.sequence.id, 2);
    }

    let before = {
        let mut client = connect();
        client.hello().expect("hello").revision
    };

    fn run_batch(sandbox: &Sandbox, args: &[&str]) -> std::process::Output {
        Command::new(env!("CARGO_BIN_EXE_nile"))
            .current_dir(sandbox.path())
            .args(["--project", P, "job", "batch"])
            .args(args)
            .output()
            .expect("nile job batch")
    }

    fn cancel_live(client: &mut nle_protocol::Client<std::io::BufReader<UnixStream>, UnixStream>) {
        for job in client.jobs().expect("job.list").jobs {
            if !job.state.is_terminal() {
                let _ = client.cancel_job(job.id);
            }
        }
    }

    // A bad selection refuses before the output directory exists.
    let refused = sandbox.file("batch-refused");
    let refused_arg = refused.display().to_string();
    let bad = run_batch(
        &sandbox,
        &["--output-dir", &refused_arg, "--sequence", "99"],
    );
    assert!(!bad.status.success(), "{bad:?}");
    assert!(
        String::from_utf8_lossy(&bad.stderr).contains("no sequence #99"),
        "{bad:?}"
    );
    assert!(
        !refused.exists(),
        "a selection refusal creates no directory"
    );

    // A malformed batch id is refused by the shared parser before any wire
    // call or directory creation.
    let bad_batch_dir = sandbox.file("batch-bad-id");
    let bad_batch_arg = bad_batch_dir.display().to_string();
    let bad_batch = run_batch(
        &sandbox,
        &["--output-dir", &bad_batch_arg, "--batch", "bad id"],
    );
    assert!(!bad_batch.status.success(), "{bad_batch:?}");
    assert!(
        String::from_utf8_lossy(&bad_batch.stderr).contains("batch id must be"),
        "{bad_batch:?}"
    );
    assert!(!bad_batch_dir.exists(), "a bad batch id creates nothing");

    // Duplicate ids are refused too, before any directory or job.
    let duplicate_dir = sandbox.file("batch-duplicate");
    let duplicate_arg = duplicate_dir.display().to_string();
    let duplicate = run_batch(
        &sandbox,
        &[
            "--output-dir",
            &duplicate_arg,
            "--sequence",
            "2",
            "--sequence",
            "2",
        ],
    );
    assert!(!duplicate.status.success(), "{duplicate:?}");
    assert!(
        String::from_utf8_lossy(&duplicate.stderr).contains("more than once"),
        "{duplicate:?}"
    );
    assert!(
        !duplicate_dir.exists(),
        "a duplicate refusal creates no directory"
    );

    // An existing render refuses the batch before any submit: no job appears
    // and the directory keeps only the file the user already had.
    let existing = sandbox.file("batch-existing");
    std::fs::create_dir(&existing).expect("mkdir");
    std::fs::write(existing.join("sequence-1.mp4"), b"an old render").expect("write");
    let existing_arg = existing.display().to_string();
    let collision = run_batch(&sandbox, &["--output-dir", &existing_arg]);
    assert!(!collision.status.success(), "{collision:?}");
    assert!(
        String::from_utf8_lossy(&collision.stderr).contains("already exists"),
        "{collision:?}"
    );
    {
        let mut client = connect();
        let jobs = client.jobs().expect("job.list");
        assert!(
            jobs.jobs.is_empty(),
            "the existing-file refusal queued nothing: {jobs:?}"
        );
    }
    assert_eq!(
        std::fs::read_dir(&existing).expect("read_dir").count(),
        1,
        "the refusal wrote no second output"
    );

    // No `--sequence`: every sequence, in listing order, into sequence-<id>.mp4.
    let dir = sandbox.file("batch");
    let dir_arg = dir.display().to_string();
    let batch = run_batch(
        &sandbox,
        &[
            "--output-dir",
            &dir_arg,
            "--preset",
            "preview",
            "--crf",
            "30",
        ],
    );
    assert!(batch.status.success(), "{batch:?}");
    let stdout = String::from_utf8_lossy(&batch.stdout);
    for (id, sequence) in [(1, 1), (2, 2)] {
        let output = dir.join(format!("sequence-{sequence}.mp4"));
        let line = format!(
            "queued job #{id} for sequence #{sequence} → {}",
            output.display()
        );
        assert!(stdout.contains(&line), "missing {line:?} in {stdout}");
    }

    let mut client = connect();
    let queued = client.jobs().expect("job.list");
    assert_eq!(queued.jobs.len(), 2, "{queued:?}");
    let batch_id = queued.jobs[0]
        .batch
        .clone()
        .expect("a job batch records its id");
    assert!(
        stdout.contains(&format!("(batch {batch_id})")),
        "each queued line names the batch: {stdout}"
    );
    assert!(
        stdout.contains(&format!("batch {batch_id}: queued 2 job(s)")),
        "the batch summary names the batch: {stdout}"
    );
    for (job, sequence) in queued.jobs.iter().zip([1u32, 2]) {
        assert_eq!(job.sequence, sequence);
        assert_eq!(job.batch.as_ref(), Some(&batch_id));
        assert_eq!(job.output, dir.join(format!("sequence-{sequence}.mp4")));
    }

    // `job ls --batch ID` filters to the group and prints its batch id.
    let filtered = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args(["--project", P, "job", "ls", "--batch", batch_id.as_str()])
        .output()
        .expect("job ls filtered");
    assert!(filtered.status.success(), "{filtered:?}");
    let filtered = String::from_utf8_lossy(&filtered.stdout);
    assert!(filtered.contains("#1"), "{filtered}");
    assert!(filtered.contains("#2"), "{filtered}");
    assert!(
        filtered.contains(&format!("batch {batch_id}")),
        "{filtered}"
    );

    // `job cancel --batch ID` cancels the group's non-terminal jobs instead
    // of waiting for two full exports.
    let cancelled = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args([
            "--project",
            P,
            "job",
            "cancel",
            "--batch",
            batch_id.as_str(),
        ])
        .output()
        .expect("job cancel batch");
    assert!(cancelled.status.success(), "{cancelled:?}");
    let cancel_text = format!(
        "{}{}",
        String::from_utf8_lossy(&cancelled.stdout),
        String::from_utf8_lossy(&cancelled.stderr)
    );
    assert!(cancel_text.contains(batch_id.as_str()), "{cancel_text}");
    cancel_live(&mut client);

    // A relative `--output-dir` resolves against the client's cwd.
    let relative = run_batch(
        &sandbox,
        &["--output-dir", "renders", "--preset", "preview"],
    );
    assert!(relative.status.success(), "{relative:?}");
    let relative_dir = sandbox.path().join("renders");
    assert!(
        relative_dir.is_dir(),
        "the relative directory resolved against the client cwd"
    );
    // The client resolves a relative `--output-dir` with `current_dir()`, which
    // returns the real path: on macOS that is `/private/var/...` even when
    // `TMPDIR` spells the same directory `/var/...`.
    let resolved_dir = relative_dir
        .canonicalize()
        .expect("the relative render directory exists");
    let relative_jobs = client.jobs().expect("job.list").jobs;
    assert_eq!(relative_jobs.len(), 4, "{relative_jobs:?}");
    let relative_batch = relative_jobs[2]
        .batch
        .clone()
        .expect("the second batch records its own id");
    assert_ne!(relative_batch, batch_id);
    for (job, (id, sequence)) in relative_jobs[2..].iter().zip([(3u64, 1u32), (4, 2)]) {
        assert_eq!(job.id, id);
        assert_eq!(job.sequence, sequence);
        assert_eq!(job.batch.as_ref(), Some(&relative_batch));
        assert_eq!(
            job.output,
            resolved_dir.join(format!("sequence-{sequence}.mp4"))
        );
    }
    cancel_live(&mut client);

    // Explicit ids keep the command-line order, not the listing order, and
    // `--batch` sets one caller-chosen group id for every job.
    let ordered_dir = sandbox.file("batch-ordered");
    let ordered_arg = ordered_dir.display().to_string();
    let ordered = run_batch(
        &sandbox,
        &[
            "--output-dir",
            &ordered_arg,
            "--batch",
            "ordered-7",
            "--preset",
            "preview",
            "--sequence",
            "2",
            "--sequence",
            "1",
        ],
    );
    assert!(ordered.status.success(), "{ordered:?}");
    let stdout = String::from_utf8_lossy(&ordered.stdout);
    for (id, sequence) in [(5, 2), (6, 1)] {
        let output = ordered_dir.join(format!("sequence-{sequence}.mp4"));
        let line = format!(
            "queued job #{id} for sequence #{sequence} → {} (batch ordered-7)",
            output.display()
        );
        assert!(stdout.contains(&line), "missing {line:?} in {stdout}");
    }
    assert!(
        stdout.find("queued job #5").expect("#5") < stdout.find("queued job #6").expect("#6"),
        "sequence 2 was queued before sequence 1: {stdout}"
    );
    assert!(
        stdout.contains("batch ordered-7: queued 2 job(s)"),
        "{stdout}"
    );
    let ordered_jobs = client.jobs().expect("job.list").jobs;
    assert_eq!(ordered_jobs.len(), 6, "{ordered_jobs:?}");
    assert_eq!(
        (ordered_jobs[4].id, ordered_jobs[4].sequence),
        (5, 2),
        "the explicit order drives ids"
    );
    assert_eq!(
        (ordered_jobs[5].id, ordered_jobs[5].sequence),
        (6, 1),
        "the explicit order drives ids"
    );
    assert_eq!(ordered_jobs[4].output, ordered_dir.join("sequence-2.mp4"));
    assert_eq!(ordered_jobs[5].output, ordered_dir.join("sequence-1.mp4"));
    let ordered_batch = nle_core::jobs::BatchId::parse("ordered-7").expect("batch");
    assert_eq!(ordered_jobs[4].batch.as_ref(), Some(&ordered_batch));
    assert_eq!(ordered_jobs[5].batch.as_ref(), Some(&ordered_batch));
    cancel_live(&mut client);

    // Let the cancellations land before the read-only probe: a terminal update
    // writes job.json, and a read-only jobs dir would stall it.
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let jobs = client.jobs().expect("job.list").jobs;
        assert_eq!(jobs.len(), 6, "{jobs:?}");
        if jobs.iter().all(|job| job.state.is_terminal()) {
            break;
        }
        assert!(Instant::now() < deadline, "jobs did not stop: {jobs:?}");
        std::thread::sleep(Duration::from_millis(50));
    }

    // A submit can fail after the batch created its directory. A read-only
    // jobs dir makes that deterministic; with nothing queued, the directory
    // this batch created must go. Root ignores permissions, so probe first.
    let jobs_dir = nle_store::state::jobs_dir(&sandbox.file(P));
    assert!(jobs_dir.is_dir(), "the server made its jobs directory");
    let original = std::fs::metadata(&jobs_dir)
        .expect("jobs metadata")
        .permissions();
    std::fs::set_permissions(&jobs_dir, std::fs::Permissions::from_mode(0o555))
        .expect("chmod the jobs dir");
    let blocked = std::fs::create_dir(jobs_dir.join("probe")).is_err();
    if blocked {
        let nowrite = sandbox.file("batch-nowrite");
        let nowrite_arg = nowrite.display().to_string();
        let failed = run_batch(
            &sandbox,
            &[
                "--output-dir",
                &nowrite_arg,
                "--batch",
                "blocked-1",
                "--preset",
                "preview",
            ],
        );
        assert!(!failed.status.success(), "{failed:?}");
        let stderr = String::from_utf8_lossy(&failed.stderr);
        assert!(
            stderr.contains("submit sequence #1 in batch blocked-1"),
            "{failed:?}"
        );
        assert!(
            !nowrite.exists(),
            "a zero-queued batch removes the directory it created"
        );
        let jobs = client.jobs().expect("job.list").jobs;
        assert_eq!(jobs.len(), 6, "the failed submit queued nothing: {jobs:?}");
    } else {
        let _ = std::fs::remove_dir(jobs_dir.join("probe"));
    }
    std::fs::set_permissions(&jobs_dir, original).expect("restore the jobs dir");

    let hello = client.hello().expect("hello");
    assert_eq!(
        hello.revision, before,
        "a batch submit is not a model write"
    );

    // Pruning with `--batch` removes only that group's terminal jobs and
    // names the batch; the other four jobs stay in the queue. Retention order
    // is by finish time, not id, so a running cancel finishing after a queued
    // cancel may print #2 before #1; the core retention test pins the order.
    let pruned = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args([
            "--project",
            P,
            "job",
            "prune",
            "--batch",
            batch_id.as_str(),
            "--keep",
            "0",
        ])
        .output()
        .expect("job prune batch");
    assert!(pruned.status.success(), "{pruned:?}");
    let stdout = String::from_utf8_lossy(&pruned.stdout);
    let line = stdout
        .lines()
        .find(|line| line.starts_with(&format!("pruned 2 job(s) in batch {batch_id}:")))
        .expect("prune line");
    let (_, ids) = line.rsplit_once(": ").expect("ids");
    let mut ids: Vec<&str> = ids.split(' ').collect();
    ids.sort_unstable();
    assert_eq!(ids, ["#1", "#2"], "{stdout}");
    let remaining = client.jobs().expect("job.list").jobs;
    assert_eq!(remaining.len(), 4, "{remaining:?}");
    assert!(
        remaining
            .iter()
            .all(|job| job.batch.as_ref() != Some(&batch_id))
    );

    let empty = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args(["--project", P, "job", "ls", "--batch", batch_id.as_str()])
        .output()
        .expect("job ls pruned batch");
    assert!(empty.status.success(), "{empty:?}");
    assert!(
        String::from_utf8_lossy(&empty.stdout).contains(&format!("no jobs in batch {batch_id}")),
        "{empty:?}"
    );
    drop(server);
}
