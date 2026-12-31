use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

use crate::{log, say_err};

use nle_protocol::{Call, Event, Handler, Reply, RpcError, Server};

#[cfg(unix)]
use crate::session::lock::{Owner, SessionLock};

use super::events::{self, ChannelWriter};
use super::{EventBus, ServeHandler};

#[cfg(unix)]
struct SocketGuard(PathBuf);

#[cfg(unix)]
impl Drop for SocketGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Default grace period between the first byte of a frame and its newline.
pub(crate) const PARTIAL_FRAME_DEADLINE: Duration = Duration::from_secs(5);

/// Read timeout. The adapter wakes this often to poll for the partial
/// deadline; it is not an idle timeout.
pub(crate) const FRAME_POLL: Duration = Duration::from_millis(100);

/// A socket peer that stops draining replies eventually fills the write
/// queue and kernel buffer; without a write deadline its writer thread (and
/// then the connection thread blocked on the full channel) would wedge
/// forever. Time out the blocked write and close this connection instead.
pub(super) const SOCKET_WRITE_TIMEOUT: Duration = Duration::from_secs(2);

/// A `Read` adapter that leaves idle connections alone but gives up on a
/// half-received frame.
///
/// A blocking `UnixStream` read with no timeout wedges its connection thread
/// forever when a peer sends `{"id":1` and then stops. A coarse read timeout
/// is wrong: it would also disconnect an idle TUI or agent. So the socket
/// gets a short `set_read_timeout` (the poll), and this adapter swallows
/// `WouldBlock`/`TimedOut` while no frame bytes are pending. Once bytes since
/// the last newline have arrived, their `deadline` starts ticking; on
/// expiry it returns `TimedOut`, which ends only this connection's serve loop.
///
/// The deadline is checked after a successful read as well as after a poll:
/// a peer that trickles a byte just inside `poll` would otherwise keep every
/// read in the `Ok` arm and never reach the check.
///
/// The inner reader is a type parameter so tests can script reads instead of
/// waiting on a real peer. `new` takes both durations so tests use tens of
/// milliseconds.
pub(crate) struct FrameDeadline<S> {
    inner: S,
    deadline: Duration,
    poll: Duration,
    /// Start of the current unterminated frame, or `None` between frames.
    partial_since: Option<Instant>,
}

impl<S> FrameDeadline<S> {
    pub(crate) fn new(inner: S, deadline: Duration, poll: Duration) -> Self {
        Self {
            inner,
            deadline,
            poll,
            partial_since: None,
        }
    }

    /// Track frame state from the bytes just read. A chunk ending in a newline
    /// starts a fresh (empty) frame; one with a newline in the middle starts
    /// the trailing frame now; a chunk with no newline keeps the original
    /// start, so a trickle cannot postpone the deadline.
    fn observe(&mut self, bytes: &[u8], now: Instant) {
        let Some(&last) = bytes.last() else { return };
        if last == b'\n' {
            self.partial_since = None;
        } else if bytes.contains(&b'\n') || self.partial_since.is_none() {
            self.partial_since = Some(now);
        }
    }

    /// Whether the pending frame has outlived its grace period. Time-based,
    /// not read-count-based, so a byte every 50 ms cannot reset it.
    fn expired(&self) -> bool {
        self.partial_since
            .is_some_and(|start| start.elapsed() >= self.deadline)
    }

    fn deadline_error(&self) -> io::Error {
        io::Error::new(
            io::ErrorKind::TimedOut,
            format!(
                "partial frame: no newline within {:?} (closing this connection)",
                self.deadline
            ),
        )
    }
}

impl<S: Read> Read for FrameDeadline<S> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            match self.inner.read(buf) {
                Ok(read) if read > 0 => {
                    // Check the frame that was pending *before* this read: a
                    // newline arriving after the deadline does not rescue it,
                    // and bytes without one cannot move the start.
                    if self.expired() {
                        return Err(self.deadline_error());
                    }
                    self.observe(&buf[..read], Instant::now());
                    return Ok(read);
                }
                Ok(_) => return Ok(0),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    if self.expired() {
                        return Err(self.deadline_error());
                    }
                    thread::sleep(self.poll);
                }
                Err(e) => return Err(e),
            }
        }
    }
}

/// A pollable stdin. `Stdin` has no `set_read_timeout`, so a helper thread owns
/// the blocking read and forwards each non-empty chunk over a one-slot channel;
/// an empty channel is `WouldBlock` and a closed one is EOF. The short wait
/// lets an active writer keep streaming large frames without hitting
/// [`FrameDeadline`]'s 100 ms poll sleep between chunks. That lets
/// [`FrameDeadline`] apply the same partial-frame policy to `--stdio` as to a
/// socket without ever letting an idle pipe wedge the process.
pub(crate) struct StdinPump {
    chunks: std::sync::mpsc::Receiver<io::Result<Vec<u8>>>,
    pending: Vec<u8>,
    eof: bool,
}

/// How long a pollable stdin waits for the next chunk before reporting
/// `WouldBlock`; active writers refill the channel well inside this window.
const STDIN_WAIT: Duration = Duration::from_millis(50);

impl StdinPump {
    pub(crate) fn spawn() -> Result<Self> {
        let (tx, chunks) = std::sync::mpsc::sync_channel(1);
        thread::Builder::new()
            .name("nile-stdin".into())
            .spawn(move || {
                let stdin = io::stdin();
                let mut stdin = stdin.lock();
                let mut buf = [0u8; 8192];
                loop {
                    match stdin.read(&mut buf) {
                        Ok(0) => break,
                        Ok(read) => {
                            if tx.send(Ok(buf[..read].to_vec())).is_err() {
                                break;
                            }
                        }
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                        Err(e) => {
                            let _ = tx.send(Err(e));
                            break;
                        }
                    }
                }
            })
            .context("spawn the stdin pump")?;
        Ok(Self {
            chunks,
            pending: Vec::new(),
            eof: false,
        })
    }
}

impl Read for StdinPump {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if !self.pending.is_empty() {
                let read = buf.len().min(self.pending.len());
                buf[..read].copy_from_slice(&self.pending[..read]);
                self.pending.drain(..read);
                return Ok(read);
            }
            if self.eof {
                return Ok(0);
            }
            match self.chunks.recv_timeout(STDIN_WAIT) {
                Ok(Ok(chunk)) => self.pending = chunk,
                Ok(Err(e)) => return Err(e),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => self.eof = true,
            }
        }
    }
}

#[cfg(unix)]
pub(super) struct BoundSocket {
    listener: std::os::unix::net::UnixListener,
    /// Removes the socket/lock on drop, including a handler-build failure.
    _socket: SocketGuard,
    _lock: SessionLock,
}

#[cfg(unix)]
pub(super) fn bind_socket(project_path: &Path) -> Result<BoundSocket> {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};

    let socket = nle_store::state::session_socket_path(project_path);
    let state_dir = nle_store::state::state_dir(project_path);
    // The socket is bound before its own 0600 chmod, so for a moment it has
    // the umask-derived mode. Make the directory 0700 first: no other user
    // can traverse to the socket during that window (and the lock file is
    // created inside it afterwards). `SessionLock::acquire` would create the
    // directory anyway; chmod before bind is what closes the race without
    // touching the process umask.
    nle_store::state::create_private_dir(&state_dir)
        .context("create the private project state directory")?;
    let lock = SessionLock::acquire(project_path, Owner::Serve)?;
    // With the lock held, an unconnectable socket is stale and safe to
    // replace; a live one belongs to an older/foreign server.
    match UnixStream::connect(&socket) {
        Ok(_) => anyhow::bail!(
            "already serving {} (socket {})",
            project_path.display(),
            socket.display()
        ),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            let _ = fs::remove_file(&socket);
        }
        Err(e) => return Err(e).context("check the project socket"),
    }
    let listener = UnixListener::bind(&socket).context("bind the project socket")?;
    let guard = SocketGuard(socket.clone());
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))
        .context("set socket permissions")?;
    say_err!("serving {} on {}", project_path.display(), socket.display());
    Ok(BoundSocket {
        listener,
        _socket: guard,
        _lock: lock,
    })
}

#[cfg(unix)]
pub(super) fn serve_bound(bound: BoundSocket, handler: ServeHandler) -> Result<()> {
    let bus = Arc::clone(&handler.bus);
    let shared = Arc::new(Mutex::new(handler));
    for stream in bound.listener.incoming() {
        match stream {
            Ok(stream) => spawn_connection(Arc::clone(&shared), Arc::clone(&bus), stream),
            Err(e) => log::line(&format!("project socket accept failed: {e}")),
        }
    }
    Ok(())
}

/// Start one connection's reader on this thread and its writer on the bus's
/// channel. The socket is cloned once per direction: the reader keeps the
/// partial-frame deadline; the writer thread owns the write half.
#[cfg(unix)]
fn spawn_connection(
    shared: Arc<Mutex<ServeHandler>>,
    bus: Arc<EventBus>,
    stream: std::os::unix::net::UnixStream,
) {
    let reader = match stream.try_clone() {
        Ok(reader) => reader,
        Err(e) => {
            log::line(&format!("project socket clone failed: {e}"));
            return;
        }
    };
    let writer = match stream.try_clone() {
        Ok(writer) => writer,
        Err(e) => {
            log::line(&format!("project socket clone failed: {e}"));
            return;
        }
    };
    // The poll interval is the socket read timeout; the adapter retries while
    // the connection is idle and enforces the partial-frame deadline itself.
    if let Err(e) = reader.set_read_timeout(Some(FRAME_POLL)) {
        log::line(&format!("project socket timeout setup failed: {e}"));
        return;
    }
    if let Err(e) = writer.set_write_timeout(Some(SOCKET_WRITE_TIMEOUT)) {
        log::line(&format!("project socket write timeout setup failed: {e}"));
        return;
    }
    thread::spawn(move || {
        let (sender, receiver) = std::sync::mpsc::sync_channel(events::WRITER_QUEUE);
        let (writer, _progress) = match events::spawn_writer(writer, receiver) {
            Ok(writer) => writer,
            Err(e) => {
                log::line(&format!("project socket writer failed to start: {e}"));
                return;
            }
        };
        let id = bus.connect(sender.clone());
        // The guard owns the bus id, socket and writer, so a panic inside
        // `serve` still disconnects and joins the writer. It is declared
        // before the server: locals drop in reverse order, so the server's
        // sender closes the channel first and `join` cannot block.
        let cleanup = ConnectionCleanup {
            bus,
            id,
            stream,
            writer: Some(writer),
        };
        let handler = ConnectionHandler {
            shared,
            events: Vec::new(),
            client: id,
        };
        let reader = FrameDeadline::new(reader, PARTIAL_FRAME_DEADLINE, FRAME_POLL);
        let mut server = Server::new(BufReader::new(reader), ChannelWriter::new(sender), handler);
        let result = server.serve();
        drop(server);
        drop(cleanup);
        match result {
            Ok(()) => {}
            Err(nle_protocol::ServerError::Io(e)) if e.kind() == io::ErrorKind::TimedOut => {
                log::line(&format!(
                    "project socket connection closed: partial frame exceeded \
                     {PARTIAL_FRAME_DEADLINE:?} without a newline"
                ));
            }
            Err(e) => log::line(&format!("project socket connection ended: {e}")),
        }
    });
}

/// Disconnect the bus id, shut the socket and join the writer on both the
/// normal path and a panic inside `serve`.
#[cfg(unix)]
struct ConnectionCleanup {
    bus: Arc<EventBus>,
    id: u64,
    stream: std::os::unix::net::UnixStream,
    writer: Option<std::thread::JoinHandle<()>>,
}

#[cfg(unix)]
impl Drop for ConnectionCleanup {
    fn drop(&mut self) {
        self.bus.disconnect(self.id);
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

/// One connection's event buffer. Calls serialize on the shared handler, so
/// events cannot be routed to another client.
#[cfg(unix)]
pub(super) struct ConnectionHandler {
    pub(super) shared: Arc<Mutex<ServeHandler>>,
    pub(super) events: Vec<Event>,
    /// The bus id this connection registered; it is the client token `hello`
    /// reports and the register/anchor owners compare against.
    pub(super) client: u64,
}

#[cfg(unix)]
impl Handler for ConnectionHandler {
    fn handle(&mut self, call: &Call) -> Result<Reply, RpcError> {
        let mut handler = match self.shared.lock() {
            Ok(handler) => handler,
            Err(poisoned) => {
                // A handler panicked while it held this lock. The value is
                // still sound (only the mutex is marked poisoned), but the
                // project may hold a half-applied edit, so latch the handler
                // read-only *before* clearing the poison: `ensure_writable`
                // then refuses every later mutation while reads keep
                // working. Clearing the poison only stops every call from
                // taking this branch; it cannot re-enable a write.
                let mut handler = poisoned.into_inner();
                handler
                    .poisoned
                    .get_or_insert_with(|| "a connection handler panicked".into());
                // The panicking call never got a reply, so its queued events
                // must not leak to this connection either.
                handler.events.clear();
                self.shared.clear_poison();
                handler
            }
        };
        handler.ownership.client = Some(self.client);
        // Analysis/transcribe intercepts below bypass `ServeHandler::handle`,
        // so refresh foreign writes here before they resolve assets/groups
        // from the session snapshot; every call sees the same adoption rule.
        handler.refresh_foreign();
        // An analysis run resolves under the lock (asset/probe/allowlist) and
        // then executes without it: sampling and the detector child may take
        // seconds, and other connections must still reach `project.show`.
        // Every other call stays under the shared lock.
        match handler.prepare_analysis(call) {
            Ok(Some(job)) => {
                self.events.extend(handler.take_events());
                drop(handler);
                job.run()
            }
            Ok(None) => match handler.prepare_perception(call) {
                // A contact sheet samples frames through ffmpeg, so it also
                // runs outside the shared handler lock.
                Ok(Some(job)) => {
                    self.events.extend(handler.take_events());
                    drop(handler);
                    job.run()
                }
                Ok(None) => match handler.prepare_transcribe(call) {
                    // The transcribe body runs ffmpeg and Python, so it joins
                    // the analysis jobs outside the shared lock.
                    Ok(Some(job)) => {
                        self.events.extend(handler.take_events());
                        drop(handler);
                        job.run()
                    }
                    Ok(None) => {
                        let reply = handler.handle(call);
                        self.events.extend(handler.take_events());
                        reply
                    }
                    Err(error) => {
                        self.events.extend(handler.take_events());
                        Err(error)
                    }
                },
                Err(error) => {
                    self.events.extend(handler.take_events());
                    Err(error)
                }
            },
            Err(error) => {
                self.events.extend(handler.take_events());
                Err(error)
            }
        }
    }

    fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }
}
