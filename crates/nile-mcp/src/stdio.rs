//! Bounded MCP stdio reads for the socket bridge.
//!
//! `Stdin` has no `set_read_timeout`, so a blocking reader wedges the process
//! when a client sends bytes without a newline and then stops. A helper thread
//! owns the blocking read and forwards chunks over a one-slot channel; the
//! pollable adapter plus [`FrameDeadline`] give an idle connection unlimited
//! time while a half-received frame expires. This mirrors the serve transport
//! policy without moving timeout ownership into `nle-protocol`.

use std::io::{self, Read};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

/// Grace period between the first byte of a frame and its newline.
pub(crate) const PARTIAL_FRAME_DEADLINE: Duration = Duration::from_secs(5);

/// Poll interval while waiting for the next stdin chunk.
pub(crate) const FRAME_POLL: Duration = Duration::from_millis(100);

/// A `Read` adapter that leaves idle connections alone but gives up on a
/// half-received frame. The deadline is also checked after a successful read
/// so a slow byte trickle cannot postpone it.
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

    fn observe(&mut self, bytes: &[u8], now: Instant) {
        let Some(&last) = bytes.last() else { return };
        if last == b'\n' {
            self.partial_since = None;
        } else if bytes.contains(&b'\n') || self.partial_since.is_none() {
            self.partial_since = Some(now);
        }
    }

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

/// A pollable stdin: a helper thread performs the blocking read and forwards
/// each non-empty chunk over a one-slot channel. An empty channel is
/// `WouldBlock` and a closed one is EOF. The short wait keeps an active writer
/// streaming a large frame without hitting [`FrameDeadline`]'s poll sleep
/// between chunks.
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
            .name("nile-mcp-stdin".into())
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
