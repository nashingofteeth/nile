use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

use crate::{log, say_err};

use nle_protocol::{Call, Event, Handler, Reply, RpcError, Server};

use super::ServeHandler;

#[cfg(unix)]
struct SocketGuard(PathBuf);

#[cfg(unix)]
impl Drop for SocketGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[cfg(unix)]
struct LockGuard(PathBuf);

#[cfg(unix)]
impl Drop for LockGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    std::process::Command::new("kill")
        .arg("-0")
        .arg(pid.to_string())
        .status()
        .is_ok_and(|status| status.success())
}

/// Serialize startup before touching the socket path. The lock's PID lets a
/// later server distinguish a live/starting owner from a crash leftover.
#[cfg(unix)]
fn acquire_lock(project_path: &Path, socket: &Path, lock: &Path) -> Result<LockGuard> {
    use std::fs::{self, OpenOptions};
    use std::io::Write as _;
    use std::os::unix::net::UnixStream;

    for _ in 0..4 {
        match OpenOptions::new().write(true).create_new(true).open(lock) {
            Ok(mut file) => {
                writeln!(file, "{}", std::process::id()).context("write the server lock")?;
                return Ok(LockGuard(lock.to_path_buf()));
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                match UnixStream::connect(socket) {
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
                        let stale = fs::read_to_string(lock)
                            .ok()
                            .and_then(|text| text.trim().parse::<u32>().ok());
                        if stale.is_some_and(pid_alive) {
                            anyhow::bail!(
                                "serving is starting for {} (pid {})",
                                project_path.display(),
                                stale.unwrap_or(0)
                            );
                        }
                        // Re-read before unlink so a lock re-created between
                        // the check and removal is not the one we discard.
                        let unchanged = fs::read_to_string(lock)
                            .ok()
                            .and_then(|text| text.trim().parse::<u32>().ok())
                            == stale;
                        if unchanged {
                            let _ = fs::remove_file(lock);
                        }
                    }
                    Err(e) => return Err(e).context("check the project socket"),
                }
            }
            Err(e) => return Err(e).context("create the server lock"),
        }
    }
    anyhow::bail!(
        "could not acquire the server lock for {} ({})",
        project_path.display(),
        lock.display()
    )
}

/// Default grace period between the first byte of a frame and its newline.
pub(super) const PARTIAL_FRAME_DEADLINE: Duration = Duration::from_secs(5);

/// Read timeout. The adapter wakes this often to poll for the partial
/// deadline; it is not an idle timeout.
pub(super) const FRAME_POLL: Duration = Duration::from_millis(100);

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
pub(super) struct FrameDeadline<S> {
    inner: S,
    deadline: Duration,
    poll: Duration,
    /// Start of the current unterminated frame, or `None` between frames.
    partial_since: Option<Instant>,
}

impl<S> FrameDeadline<S> {
    pub(super) fn new(inner: S, deadline: Duration, poll: Duration) -> Self {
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
/// an empty channel is `WouldBlock` and a closed one is EOF. That lets
/// [`FrameDeadline`] apply the same partial-frame policy to `--stdio` as to a
/// socket without ever letting an idle pipe wedge the process.
pub(super) struct StdinPump {
    chunks: std::sync::mpsc::Receiver<io::Result<Vec<u8>>>,
    pending: Vec<u8>,
    eof: bool,
}

impl StdinPump {
    pub(super) fn spawn() -> Result<Self> {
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
            match self.chunks.try_recv() {
                Ok(Ok(chunk)) => self.pending = chunk,
                Ok(Err(e)) => return Err(e),
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.eof = true,
            }
        }
    }
}

#[cfg(unix)]
pub(super) struct BoundSocket {
    listener: std::os::unix::net::UnixListener,
    /// Removes the socket/lock on drop, including a handler-build failure.
    _socket: SocketGuard,
    _lock: LockGuard,
}

#[cfg(unix)]
pub(super) fn bind_socket(project_path: &Path) -> Result<BoundSocket> {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};

    let socket = nle_core::state::session_socket_path(project_path);
    let lock = nle_core::state::session_lock_path(project_path);
    let dir = socket
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir).context("create the project state directory")?;
    let lock = acquire_lock(project_path, &socket, &lock)?;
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
    let shared = Arc::new(Mutex::new(handler));
    for stream in bound.listener.incoming() {
        match stream {
            Ok(stream) => spawn_connection(Arc::clone(&shared), stream),
            Err(e) => log::line(&format!("project socket accept failed: {e}")),
        }
    }
    Ok(())
}

#[cfg(unix)]
fn spawn_connection(shared: Arc<Mutex<ServeHandler>>, stream: std::os::unix::net::UnixStream) {
    let reader = match stream.try_clone() {
        Ok(reader) => reader,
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
    thread::spawn(move || {
        let handler = ConnectionHandler {
            shared,
            events: Vec::new(),
        };
        let reader = FrameDeadline::new(reader, PARTIAL_FRAME_DEADLINE, FRAME_POLL);
        let mut server = Server::new(BufReader::new(reader), stream, handler);
        match server.serve() {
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

/// One connection's event buffer. Calls serialize on the shared handler, so
/// events cannot be routed to another client.
#[cfg(unix)]
pub(super) struct ConnectionHandler {
    pub(super) shared: Arc<Mutex<ServeHandler>>,
    pub(super) events: Vec<Event>,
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
        let reply = handler.handle(call);
        self.events.extend(handler.take_events());
        reply
    }

    fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }
}
