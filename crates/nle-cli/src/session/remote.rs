use std::io::BufReader;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

use nle_core::edit::EditError;
use nle_core::{Outcome as ActionOutcome, Project, frame_of, secs_f64};
use nle_protocol::{Client, ClientError, Outcome as WireOutcome};

pub(crate) type RpcClient = Client<BufReader<UnixStream>, UnixStream>;

/// How long one request/response may wait for the server. A server that
/// accepts a connection but then stalls (SIGSTOP, a wedged handler) must not
/// block the TUI or a CLI command forever.
pub(crate) const CLIENT_READ_TIMEOUT: Duration = Duration::from_secs(30);

/// Wrap a connected socket in a blocking client with bounded read and write
/// timeouts.
///
/// `nle-protocol` deliberately owns no timeouts: the process that owns the
/// socket sets them on both halves *before* wrapping it. A stalled server
/// times out the read; a peer that stops reading times out `write_all` instead
/// of wedging the call. A timeout arrives as [`ClientError::Io`] with
/// `TimedOut`/`WouldBlock`; the stream may now be mid-frame, so the caller
/// must drop the connection rather than retry it.
pub(crate) fn client_from_stream(
    stream: UnixStream,
    timeout: Duration,
) -> std::io::Result<RpcClient> {
    let reader = stream.try_clone()?;
    reader.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    Ok(Client::new(BufReader::new(reader), stream))
}

pub(super) struct RemoteSession {
    pub(super) client: RpcClient,
    pub(super) project: Project,
    pub(super) revision: u64,
    pub(super) depth: u64,
    pub(super) last_poll: Instant,
    /// The connection is gone; stop polling and refuse remote work.
    pub(super) failed: Option<String>,
    /// A playhead save failed but the connection may still be alive (a
    /// poisoned server, for example); surface it on the next save.
    pub(super) save_error: Option<String>,
}

impl RemoteSession {
    pub(super) fn call<T>(
        &mut self,
        call: impl FnOnce(&mut RpcClient) -> Result<T, ClientError>,
    ) -> Result<T, ClientError> {
        if let Some(reason) = &self.failed {
            return Err(ClientError::Io(std::io::Error::other(reason.clone())));
        }
        match call(&mut self.client) {
            Ok(value) => Ok(value),
            Err(error) => {
                if fatal(&error) {
                    self.failed = Some(error.to_string());
                }
                Err(error)
            }
        }
    }

    pub(super) fn take_save_error(&mut self) -> Option<String> {
        self.failed.clone().or_else(|| self.save_error.take())
    }

    pub(super) fn connect(path: &Path) -> std::io::Result<Option<Self>> {
        let socket = nle_store::state::session_socket_path(path);
        let stream = match UnixStream::connect(&socket) {
            Ok(stream) => stream,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound
                        | std::io::ErrorKind::ConnectionRefused
                        | std::io::ErrorKind::InvalidInput
                ) =>
            {
                // InvalidInput includes a socket path past the platform's
                // SUN_LEN limit: no server can bind there, so the local
                // fallback is the only writer.
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        let mut client = client_from_stream(stream, CLIENT_READ_TIMEOUT)?;
        let hello = client.hello().map_err(client_io)?;
        let project = client.show().map_err(client_io)?;
        Ok(Some(Self {
            client,
            project,
            revision: hello.revision,
            depth: hello.depth,
            last_poll: Instant::now(),
            failed: None,
            save_error: None,
        }))
    }

    pub(super) fn refresh(&mut self) -> std::io::Result<()> {
        let hello = self.call(|client| client.hello()).map_err(client_io)?;
        self.project = self.call(|client| client.show()).map_err(client_io)?;
        self.revision = hello.revision;
        self.depth = hello.depth;
        self.last_poll = Instant::now();
        let _ = self.client.drain_buffered_events();
        Ok(())
    }

    pub(super) fn refresh_after(&mut self, outcome: &WireOutcome) -> std::io::Result<()> {
        self.project = self.call(|client| client.show()).map_err(client_io)?;
        self.revision = outcome.revision;
        self.depth = outcome.depth;
        self.last_poll = Instant::now();
        let _ = self.client.drain_buffered_events();
        Ok(())
    }
}

/// A read timeout is `ClientError::Io`, so it falls through as fatal: the
/// stream may be mid-frame, and retrying would desync every later reply.
fn fatal(error: &ClientError) -> bool {
    !matches!(
        error,
        ClientError::Server(_) | ClientError::Encode(_) | ClientError::UnexpectedReply(_)
    )
}

fn client_io(error: ClientError) -> std::io::Error {
    std::io::Error::other(error.to_string())
}

pub(super) fn remote_edit_error(error: ClientError) -> EditError {
    EditError::Remote(error.to_string())
}

pub(super) fn remote_action_outcome(
    outcome: &WireOutcome,
    fps: Option<&nle_core::Seconds>,
) -> Result<ActionOutcome, EditError> {
    Ok(ActionOutcome {
        desc: outcome.desc.clone(),
        changed: outcome.changed,
        playhead: outcome.playhead.map(|at| frame_of(fps, secs_f64(&at))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::os::unix::net::UnixListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    /// A listener that accepts one connection, counts complete request lines,
    /// and never replies: a server that is stalled after `accept`.
    struct StalledServer {
        client: RpcClient,
        requests: Arc<AtomicUsize>,
        /// Fires once the first request line has been read.
        first_request: mpsc::Receiver<()>,
        thread: std::thread::JoinHandle<()>,
        _dir: tempfile::TempDir,
    }

    fn stalled_pair(timeout: Duration) -> StalledServer {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("stalled.sock");
        let listener = UnixListener::bind(&path).expect("bind");
        let requests = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&requests);
        let (first_request, first_request_rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut first = Some(first_request);
            let mut buf = [0u8; 1024];
            loop {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => {
                        // Count complete request lines, not reads: one NDJSON
                        // line is the unit the client must not send twice.
                        let lines = buf[..read].iter().filter(|&&b| b == b'\n').count();
                        if lines > 0 {
                            counted.fetch_add(lines, Ordering::SeqCst);
                            if let Some(signal) = first.take() {
                                let _ = signal.send(());
                            }
                        }
                    }
                }
            }
        });
        let stream = UnixStream::connect(&path).expect("connect");
        let client = client_from_stream(stream, timeout).expect("wrap the socket");
        StalledServer {
            client,
            requests,
            first_request: first_request_rx,
            thread,
            _dir: dir,
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_stalled_server_times_out_the_client() {
        let mut server = stalled_pair(Duration::from_millis(100));
        let error = server
            .client
            .hello()
            .expect_err("a server that accepts but never replies must time out");
        assert!(
            matches!(
                &error,
                ClientError::Io(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                    )
            ),
            "{error}"
        );
        // Reaching this point is the guard: without a deadline `hello` would
        // block forever. No wall-clock bound is asserted, so a loaded runner
        // cannot turn scheduling delay into a failure.
        server
            .first_request
            .recv_timeout(Duration::from_secs(10))
            .expect("server read the request");
        assert_eq!(server.requests.load(Ordering::SeqCst), 1);
        drop(server.client);
        server.thread.join().expect("server thread");
    }

    #[cfg(unix)]
    #[test]
    fn a_stalled_reader_times_out_the_client_write() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("stalled-reader.sock");
        let listener = UnixListener::bind(&path).expect("bind");
        let (accepted_tx, accepted_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let thread = std::thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            let _ = accepted_tx.send(());
            // Hold the connection open without reading: the client's large
            // request fills the socket buffer and must hit its write timeout.
            let _ = release_rx.recv();
            drop(stream);
        });
        let stream = UnixStream::connect(&path).expect("connect");
        let client =
            client_from_stream(stream, Duration::from_millis(100)).expect("wrap the socket");
        accepted_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("server accepted");
        let mut remote = RemoteSession {
            client,
            project: Project::new(),
            revision: 0,
            depth: 0,
            last_poll: Instant::now(),
            failed: None,
            save_error: None,
        };
        let huge = nle_protocol::Call::IntentPropose {
            expert: "review-test".into(),
            expert_version: "0.1.0".into(),
            sequence: 1,
            title: "large request".into(),
            brief: "stalled reader".into(),
            scope: nle_core::IntentScope::default(),
            sequence_plan: None,
            payload: serde_json::Value::String("x".repeat(1024 * 1024)),
            actions: Vec::new(),
            expectations: Vec::new(),
            alternate: None,
            artifacts: Vec::new(),
            base_revision: 0,
        };
        let error = remote
            .call(|client| client.call(huge))
            .expect_err("a reader that never drains must time out the write");
        assert!(
            matches!(
                &error,
                ClientError::Io(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                    )
            ),
            "{error}"
        );
        assert!(
            remote.failed.is_some(),
            "a timed-out write may leave the stream mid-frame, so the session must be failed"
        );
        drop(remote);
        let _ = release_tx.send(());
        thread.join().expect("server thread");
    }

    #[cfg(unix)]
    #[test]
    fn a_timed_out_connection_is_marked_failed_not_retried() {
        let server = stalled_pair(Duration::from_millis(100));
        let mut remote = RemoteSession {
            client: server.client,
            project: Project::new(),
            revision: 0,
            depth: 0,
            last_poll: Instant::now(),
            failed: None,
            save_error: None,
        };
        let first = remote
            .call(|client| client.hello())
            .expect_err("the silent server times out");
        assert!(matches!(first, ClientError::Io(_)), "{first}");
        assert!(
            remote.failed.is_some(),
            "a read timeout desyncs the stream, so the session must be failed"
        );

        server
            .first_request
            .recv_timeout(Duration::from_secs(10))
            .expect("server read the first request");
        assert_eq!(
            server.requests.load(Ordering::SeqCst),
            1,
            "the first call sent exactly one request"
        );

        // The next call refuses without touching the dead connection, so the
        // server's request count must not move. This is deterministic: it
        // checks I/O, not wall-clock latency.
        let reason = remote.failed.clone().expect("failure recorded");
        let again = remote
            .call(|client| client.hello())
            .expect_err("a failed session stays failed");
        assert!(again.to_string().contains(&reason), "{again}");
        assert_eq!(
            server.requests.load(Ordering::SeqCst),
            1,
            "a failed session must not send another request"
        );
        drop(remote);
        server.thread.join().expect("server thread");
    }
}
