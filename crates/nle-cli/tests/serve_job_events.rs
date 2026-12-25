//! `nile serve` live job events: a worker pushes progress/terminal state to an
//! idle connection, and `nile job watch` consumes that stream.

mod common;

use common::{P, Sandbox};

/// Spawn `nile serve` on the sandbox project and wait for its socket.
#[cfg(unix)]
fn spawn_socket_server(sandbox: &Sandbox) -> std::process::Child {
    use std::os::unix::net::UnixStream;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let socket = nle_store::state::session_socket_path(&sandbox.file(P));
    let server = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args(["--project", P, "serve"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn nile serve");
    let deadline = Instant::now() + Duration::from_secs(5);
    while UnixStream::connect(&socket).is_err() {
        assert!(
            Instant::now() < deadline,
            "server never bound {}",
            socket.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    server
}

/// A socket client whose reads time out instead of hanging a broken test. The
/// timeout is a test guard, not the point: a live event should arrive long
/// before it, without any polling call.
#[cfg(unix)]
fn socket_client(
    socket: &std::path::Path,
    timeout: std::time::Duration,
) -> nle_protocol::Client<
    std::io::BufReader<std::os::unix::net::UnixStream>,
    std::os::unix::net::UnixStream,
> {
    use std::os::unix::net::UnixStream;
    let stream = UnixStream::connect(socket).expect("connect");
    let reader = stream.try_clone().expect("clone");
    reader
        .set_read_timeout(Some(timeout))
        .expect("read timeout");
    nle_protocol::Client::new(std::io::BufReader::new(reader), stream)
}

#[cfg(unix)]
#[test]
fn job_events_reach_an_idle_connection_without_another_call() {
    use std::process::Child;
    use std::time::Duration;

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
    let server = Guard(Some(spawn_socket_server(&sandbox)));

    // The watcher connects and does one call, then goes idle. The submitter is
    // a second connection: the event must fan out to both, not queue until the
    // watcher's next request.
    // Keep a clone to shorten the read timeout for the no-replay check: a
    // read timeout is a socket option, shared by the duplicated descriptors.
    let watcher_stream = std::os::unix::net::UnixStream::connect(&socket).expect("connect");
    let watcher_reader = watcher_stream.try_clone().expect("clone");
    let watcher_control = watcher_reader.try_clone().expect("control");
    watcher_reader
        .set_read_timeout(Some(Duration::from_secs(20)))
        .expect("read timeout");
    let mut watcher =
        nle_protocol::Client::new(std::io::BufReader::new(watcher_reader), watcher_stream);
    watcher.hello().expect("watcher hello");
    let mut submitter = socket_client(&socket, Duration::from_secs(20));
    let hello = submitter.hello().expect("submitter hello");
    let output = sandbox.file("pushed.mp4");
    let job = submitter
        .submit_job(
            hello.revision,
            output,
            1,
            nle_core::jobs::JobExport {
                preset: nle_core::ExportPreset::Preview,
                crf: Some(30),
                encoder_preset: None,
            },
            None,
        )
        .expect("submit");

    let mut saw_progress = false;
    let mut terminal = None;
    for _ in 0..200 {
        match watcher.next_event() {
            Ok(Some(nle_protocol::Event::JobProgress { id, .. })) if id == job.id => {
                saw_progress = true;
            }
            Ok(Some(nle_protocol::Event::JobChanged {
                id,
                state,
                report: _,
            })) if id == job.id => {
                assert!(
                    state.is_terminal(),
                    "a changed event is terminal: {state:?}"
                );
                terminal = Some(state);
                break;
            }
            Ok(Some(_)) => continue,
            Ok(None) => panic!("the server closed before job #{} finished", job.id),
            Err(error) => panic!("no async event for job #{}: {error}", job.id),
        }
    }
    assert!(
        saw_progress,
        "the start-of-render progress event is pushed live"
    );
    let state = terminal.expect("a terminal job.changed");

    // The durable record agrees, and reading it does not replay the worker
    // event on this connection: only request-path events ride a reply.
    assert_eq!(watcher.job(job.id).expect("job.get").state, state);
    let _ = watcher.jobs().expect("job.list");
    assert!(
        watcher.drain_buffered_events().is_empty(),
        "a later call must not re-deliver the pushed event"
    );
    // And nothing is waiting on the socket either: a duplicate written after
    // the reply would not be buffered by `call`.
    watcher_control
        .set_read_timeout(Some(Duration::from_millis(200)))
        .expect("short timeout");
    match watcher.next_event() {
        Err(nle_protocol::ClientError::Io(e))
            if matches!(
                e.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            ) => {}
        other => panic!("a later call must not replay the pushed event: {other:?}"),
    }
    drop(submitter);
    drop(server);
}

/// A cancel changes a queued job's durable state without a worker; a watcher
/// on another connection must still see the terminal transition and exit.
#[cfg(unix)]
#[test]
fn watching_a_job_cancelled_while_queued_exits() {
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
    let server = Guard(Some(spawn_socket_server(&sandbox)));

    let mut client = socket_client(&socket, Duration::from_secs(20));
    let hello = client.hello().expect("hello");
    let first = client
        .submit_job(
            hello.revision,
            sandbox.file("first.mp4"),
            1,
            nle_core::jobs::JobExport {
                preset: nle_core::ExportPreset::Max,
                crf: None,
                encoder_preset: None,
            },
            None,
        )
        .expect("first job");
    let second = client
        .submit_job(
            hello.revision,
            sandbox.file("second.mp4"),
            1,
            nle_core::jobs::JobExport {
                preset: nle_core::ExportPreset::Preview,
                crf: Some(30),
                encoder_preset: None,
            },
            None,
        )
        .expect("second job");

    let mut watch = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args(["--project", P, "job", "watch", &second.id.to_string()])
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn job watch");
    // Wait for the watcher's opening line: it has connected, read the record
    // and is now blocked in `next_event`, so the cancel below exercises the
    // pushed terminal rather than the terminal-at-start shortcut.
    use std::io::{BufRead, Read};
    let mut stdout = std::io::BufReader::new(watch.stdout.take().expect("watch stdout"));
    let mut first_line = String::new();
    let read = stdout.read_line(&mut first_line).expect("first watch line");
    assert!(
        read > 0 && first_line.contains("watching"),
        "the watcher is live before the cancel: {first_line:?}"
    );

    let cancelled = client.cancel_job(second.id).expect("cancel second");
    assert!(
        cancelled.state == nle_core::jobs::JobState::Cancelled
            || cancelled.state == nle_core::jobs::JobState::Running,
        "a queued job cancels immediately; a running one is left to the worker: {cancelled:?}"
    );

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = watch.try_wait().expect("wait") {
            assert!(status.success(), "watch exit: {status:?}");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "job watch did not exit after a terminal cancel"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut rest = String::new();
    stdout.read_to_string(&mut rest).expect("watch output");
    let stdout = format!("{first_line}{rest}");
    assert!(stdout.contains(&format!("#{}", second.id)), "{stdout}");
    assert!(
        stdout.contains("cancelled"),
        "the watcher saw the terminal cancel: {stdout}"
    );

    let _ = client.cancel_job(first.id);
    drop(server);
}

#[cfg(unix)]
#[test]
fn job_watch_follows_a_live_job_and_prints_a_terminal_one() {
    use std::process::{Child, Command};
    use std::time::Duration;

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
    let server = Guard(Some(spawn_socket_server(&sandbox)));

    let job = {
        let mut client = socket_client(&socket, Duration::from_secs(20));
        let hello = client.hello().expect("hello");
        client
            .submit_job(
                hello.revision,
                sandbox.file("watched.mp4"),
                1,
                nle_core::jobs::JobExport {
                    preset: nle_core::ExportPreset::Preview,
                    crf: Some(30),
                    encoder_preset: None,
                },
                None,
            )
            .expect("submit")
    };

    let watch = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args(["--project", P, "job", "watch", &job.id.to_string()])
        .output()
        .expect("job watch");
    assert!(watch.status.success(), "{watch:?}");
    let stdout = String::from_utf8_lossy(&watch.stdout);
    assert!(stdout.contains(&format!("#{}", job.id)), "{stdout}");
    assert!(
        stdout.contains("done") || stdout.contains("failed"),
        "the watch reports a terminal state: {stdout}"
    );

    // Watching an already-terminal job prints it and exits immediately.
    let again = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args(["--project", P, "job", "watch", &job.id.to_string()])
        .output()
        .expect("job watch terminal");
    assert!(again.status.success(), "{again:?}");
    let stdout = String::from_utf8_lossy(&again.stdout);
    assert!(stdout.contains(&format!("#{}", job.id)), "{stdout}");
    assert!(
        stdout.contains("done") || stdout.contains("failed"),
        "an already-terminal job is printed: {stdout}"
    );
    drop(server);
}
