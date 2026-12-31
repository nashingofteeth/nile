//! Live event fan-out for the serve loop.
//!
//! A request/response handler writes its reply on the connection's own thread.
//! A render worker, though, produces `job.progress`/`job.changed` while no call
//! is in flight, so those events cannot ride a reply. The [`EventBus`] keeps a
//! registered bounded `mpsc::SyncSender` per live connection; the worker calls
//! [`EventBus::emit`] and every connection's writer thread drains its own
//! receiver in FIFO order.
//!
//! Requests and live events share one [`Outgoing`] channel per connection, so
//! the server's `Write` calls and the worker's notifications cannot reorder
//! relative to each other: [`ChannelWriter`] implements `Write` by sending
//! `Outgoing::Bytes`, and the writer thread writes bytes and encoded events in
//! arrival order. stdout stays protocol-only because there is exactly one
//! writer thread per connection.
//!
//! With no connection registered the bus buffers events. Progress is coalesced
//! per job id (the newest update replaces the pending one); terminal events
//! are kept. The next [`EventBus::connect`] flushes the buffer before it starts
//! receiving new emissions, so a client that connects after a job started still
//! sees a starting state instead of silently missing it.
//!
//! Each connection's channel is bounded ([`WRITER_QUEUE`]): a reader that stops
//! draining it makes the bus drop further events rather than grow for the life
//! of the connection. Progress is advisory (`job.get` recovers the position)
//! and the durable record is the source of truth for terminal state.

use std::io::{self, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use nle_protocol::Event;

/// Bound on one connection's writer queue. A reader that stops draining it
/// must not make the bus (or a long render) grow without bound; progress is
/// advisory and is dropped first.
pub(crate) const WRITER_QUEUE: usize = 256;

/// Grace without writer progress after which a stalled stdio writer is
/// detached. A live slow reader keeps resetting the timer as chunks flush,
/// so its reply is not truncated; a reader that stops draining detaches after
/// this idle period instead of wedging shutdown.
pub(crate) const STDIO_WRITER_DRAIN: Duration = Duration::from_secs(2);

/// Chunk size for writer output and progress reporting. 512 bytes is the
/// POSIX minimum `PIPE_BUF`, so a blocking pipe write completes as soon as
/// that much pipe space is free, giving slow readers fine-grained progress.
const WRITE_CHUNK: usize = 512;

/// One item on a connection's writer channel. The server sends reply bytes; the
/// bus sends an event for the writer thread to encode as one NDJSON line.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Outgoing {
    /// Raw bytes already serialized by the protocol server.
    Bytes(Vec<u8>),
    /// A live notification to encode and append.
    Event(Event),
}

/// Shared fan-out state: the live writers and the coalescing buffer used while
/// there are none.
#[derive(Default)]
struct BusInner {
    writers: Vec<(u64, SyncSender<Outgoing>)>,
    buffered: Vec<Event>,
}

/// Broadcasts live events to every connected writer, buffering while none is
/// registered. `Clone` is not needed: handlers share one through `Arc`.
pub(crate) struct EventBus {
    inner: Mutex<BusInner>,
    next_id: AtomicU64,
}

impl EventBus {
    pub(crate) fn new() -> Self {
        Self {
            inner: Mutex::new(BusInner::default()),
            next_id: AtomicU64::new(1),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BusInner> {
        // A panicking writer thread must not brick the queue or every later
        // connection: the state is only a list plus a buffer, never half-valid.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Broadcast one event, or buffer it when no connection is registered.
    ///
    /// A failed send means that writer's receiver is gone; only that entry is
    /// dropped, so one dead client cannot suppress events for the rest.
    pub(crate) fn emit(&self, event: Event) {
        let mut inner = self.lock();
        if inner.writers.is_empty() {
            if let Event::JobProgress {
                id,
                state,
                progress,
            } = &event
                && let Some(Event::JobProgress {
                    state: pending_state,
                    progress: pending,
                    ..
                }) = inner.buffered.iter_mut().find(|pending| {
                    matches!(pending, Event::JobProgress { id: pending_id, .. } if pending_id == id)
                })
            {
                *pending_state = *state;
                *pending = *progress;
                return;
            }
            inner.buffered.push(event);
            return;
        }
        inner.writers.retain(|(_, sender)| {
            match sender.try_send(Outgoing::Event(event.clone())) {
                Ok(()) => true,
                // A stalled reader: drop this event rather than queue forever.
                // Progress is advisory (`job.get` recovers); a terminal event
                // is recovered from the durable record too.
                Err(TrySendError::Full(_)) => true,
                Err(TrySendError::Disconnected(_)) => false,
            }
        });
    }

    /// Register a writer and return its connection id. Buffered events are
    /// flushed into it under the same lock, so a concurrent `emit` cannot slip
    /// ahead of the backlog.
    pub(crate) fn connect(&self, sender: SyncSender<Outgoing>) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut inner = self.lock();
        let buffered = std::mem::take(&mut inner.buffered);
        for event in buffered {
            match sender.try_send(Outgoing::Event(event)) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) => break,
                Err(TrySendError::Disconnected(_)) => return id,
            }
        }
        inner.writers.push((id, sender));
        id
    }

    /// Remove exactly one connection. A stale id (already dropped by a failed
    /// send) is a no-op, never a removal of a newer connection.
    pub(crate) fn disconnect(&self, id: u64) {
        self.lock().writers.retain(|(writer, _)| *writer != id);
    }

    /// Drop buffered notifications for a job whose record was removed or
    /// pruned. A live connection may already have received them; the durable
    /// record is gone either way, and `job.get`/`job.list` are the recovery
    /// path. Returns the number of buffered entries dropped.
    pub(crate) fn discard_buffered_job(&self, id: u64) -> usize {
        let mut inner = self.lock();
        let before = inner.buffered.len();
        inner.buffered.retain(|event| match event {
            Event::JobProgress { id: event_id, .. } | Event::JobChanged { id: event_id, .. } => {
                *event_id != id
            }
            _ => true,
        });
        before - inner.buffered.len()
    }

    /// Test/diagnostic view: how many writer senders are currently registered.
    #[cfg(test)]
    fn writer_count(&self) -> usize {
        self.lock().writers.len()
    }

    /// Test-only view of the backlog while no writer is registered. The serve
    /// transport drains this through `connect`, not directly.
    #[cfg(test)]
    pub(crate) fn take_buffered(&self) -> Vec<Event> {
        std::mem::take(&mut self.lock().buffered)
    }
}

/// A `Write` sink that forwards complete NDJSON frames to a connection's
/// writer thread.
///
/// The server writes a JSON value and its newline in separate `write_all`
/// calls. Sending each call straight through would let a live event land
/// between them and corrupt the frame, so this buffers until a newline and
/// sends **one** `Outgoing::Bytes` per complete line. `flush` sends any
/// trailing partial frame (the server always terminates with a newline).
pub(crate) struct ChannelWriter {
    sender: SyncSender<Outgoing>,
    pending: Vec<u8>,
    /// A socket peer can be told to drain; stdio cannot. The stdio server
    /// turns a full queue into `WouldBlock` so the loop exits instead of
    /// wedging on output backpressure.
    block_on_full: bool,
}

impl ChannelWriter {
    pub(crate) fn new(sender: SyncSender<Outgoing>) -> Self {
        Self {
            sender,
            pending: Vec::new(),
            block_on_full: true,
        }
    }

    /// Stdio-only: never block the serve loop on a full writer queue.
    pub(crate) fn nonblocking(sender: SyncSender<Outgoing>) -> Self {
        Self {
            sender,
            pending: Vec::new(),
            block_on_full: false,
        }
    }

    fn send(&self, bytes: Vec<u8>) -> io::Result<()> {
        let item = Outgoing::Bytes(bytes);
        if self.block_on_full {
            return self.sender.send(item).map_err(|_| {
                io::Error::new(io::ErrorKind::BrokenPipe, "connection writer closed")
            });
        }
        match self.sender.try_send(item) {
            Ok(()) => Ok(()),
            Err(std::sync::mpsc::TrySendError::Full(_)) => Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "stdio writer queue is full — the peer is not draining stdout",
            )),
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "connection writer closed",
            )),
        }
    }
}

impl Write for ChannelWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.pending.extend_from_slice(buf);
        while let Some(newline) = self.pending.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=newline).collect();
            self.send(line)?;
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let bytes = std::mem::take(&mut self.pending);
        self.send(bytes)
    }
}

/// Write bytes in bounded flushed chunks and publish progress after each
/// chunk reaches the sink, so a slow consumer's activity is observable while
/// a blocked write is not.
fn write_chunks<W: Write>(sink: &mut W, bytes: &[u8], progress: &AtomicU64) -> io::Result<()> {
    for chunk in bytes.chunks(WRITE_CHUNK) {
        sink.write_all(chunk)?;
        sink.flush()?;
        progress.fetch_add(chunk.len() as u64, Ordering::SeqCst);
    }
    Ok(())
}

/// Spawn the one thread that owns a connection's write half. It writes
/// `Outgoing::Bytes` verbatim and encodes `Outgoing::Event` as `line\n`,
/// flushing in progress-reported chunks until the channel closes. Returns
/// the writer thread and its flushed-byte counter.
pub(crate) fn spawn_writer<W: Write + Send + 'static>(
    mut sink: W,
    receiver: Receiver<Outgoing>,
) -> io::Result<(JoinHandle<()>, Arc<AtomicU64>)> {
    let progress = Arc::new(AtomicU64::new(0));
    let written = Arc::clone(&progress);
    let thread = thread::Builder::new()
        .name("nile-writer".into())
        .spawn(move || {
            while let Ok(item) = receiver.recv() {
                let wrote = match item {
                    Outgoing::Bytes(bytes) => write_chunks(&mut sink, &bytes, &written),
                    Outgoing::Event(event) => {
                        let Ok(notification) = event.notification() else {
                            continue;
                        };
                        let Ok(line) = serde_json::to_string(&notification) else {
                            continue;
                        };
                        write_chunks(&mut sink, line.as_bytes(), &written)
                            .and_then(|()| write_chunks(&mut sink, b"\n", &written))
                    }
                };
                if wrote.is_err() {
                    break;
                }
            }
        })?;
    Ok((thread, progress))
}

/// Join a writer after a clean loop exit, but never wait forever: a peer
/// that stops reading stdout blocks the writer mid-`write_all` even with an
/// empty queue. While the flushed-byte counter keeps advancing, extend the
/// wait so a live slow reader gets the whole reply; detach only after
/// `grace` with no progress. Returns false when the blocked thread was
/// detached, so process exit reclaims it instead of wedging shutdown.
pub(crate) fn drain_writer(writer: JoinHandle<()>, progress: &AtomicU64, grace: Duration) -> bool {
    let mut last = progress.load(Ordering::SeqCst);
    let mut idle_since = Instant::now();
    loop {
        if writer.is_finished() {
            let _ = writer.join();
            return true;
        }
        let now = Instant::now();
        let current = progress.load(Ordering::SeqCst);
        if current != last {
            last = current;
            idle_since = now;
        } else if now.duration_since(idle_since) >= grace {
            drop(writer);
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

/// The bus every `ServeHandler` carries. A separate constructor keeps the two
/// callers (`nile serve`, `nile mcp`) from forgetting it.
pub(crate) fn new_bus() -> Arc<EventBus> {
    Arc::new(EventBus::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::jobs::{JobProgress, JobState};
    use std::sync::mpsc::sync_channel;

    fn progress(id: u64, done: u64, total: u64) -> Event {
        Event::JobProgress {
            id,
            state: JobState::Running,
            progress: JobProgress { done, total },
        }
    }

    fn changed(id: u64) -> Event {
        Event::JobChanged {
            id,
            state: JobState::Done,
            report: None,
        }
    }

    fn connect(bus: &EventBus) -> (Receiver<Outgoing>, u64) {
        let (tx, rx) = sync_channel(WRITER_QUEUE);
        let id = bus.connect(tx);
        (rx, id)
    }

    fn events(rx: &Receiver<Outgoing>) -> Vec<Event> {
        rx.try_iter()
            .filter_map(|item| match item {
                Outgoing::Event(event) => Some(event),
                Outgoing::Bytes(_) => None,
            })
            .collect()
    }

    #[test]
    fn no_writer_buffers_and_connect_flushes() {
        let bus = EventBus::new();
        bus.emit(progress(1, 0, 100));
        bus.emit(changed(1));
        assert_eq!(bus.writer_count(), 0);

        let (rx, _id) = connect(&bus);
        assert_eq!(events(&rx), vec![progress(1, 0, 100), changed(1)]);
    }

    #[test]
    fn buffered_progress_coalesces_per_id_and_keeps_terminal_events() {
        let bus = EventBus::new();
        bus.emit(progress(1, 10, 100));
        bus.emit(progress(2, 3, 50));
        bus.emit(progress(1, 40, 100));
        bus.emit(changed(1));
        bus.emit(progress(1, 99, 100));

        let (rx, _id) = connect(&bus);
        let got = events(&rx);
        assert_eq!(
            got,
            vec![progress(1, 99, 100), progress(2, 3, 50), changed(1),],
            "one coalesced row per id, in first-seen order; terminal rows stay"
        );
    }

    #[test]
    fn two_writers_both_receive_and_a_dropped_writer_is_pruned() {
        let bus = EventBus::new();
        let (first_rx, _first) = connect(&bus);
        let (second_rx, second) = connect(&bus);
        bus.emit(progress(7, 1, 2));
        assert_eq!(events(&first_rx), vec![progress(7, 1, 2)]);
        assert_eq!(events(&second_rx), vec![progress(7, 1, 2)]);

        drop(first_rx);
        bus.emit(changed(7));
        assert_eq!(bus.writer_count(), 1, "the dead sender is dropped");
        assert_eq!(events(&second_rx), vec![changed(7)]);

        // A fresh connection is not suppressed by the dead one.
        let (third_rx, _third) = connect(&bus);
        bus.emit(progress(8, 0, 9));
        assert_eq!(events(&second_rx), vec![progress(8, 0, 9)]);
        assert_eq!(events(&third_rx), vec![progress(8, 0, 9)]);
        bus.disconnect(second);
        assert_eq!(bus.writer_count(), 1);
    }

    #[test]
    fn disconnecting_a_stale_generation_keeps_the_live_writer() {
        let bus = EventBus::new();
        let (first_rx, first) = connect(&bus);
        bus.disconnect(first);
        // Disconnecting an id that is already gone (or was pruned by a failed
        // send) must not remove a different, live connection.
        bus.disconnect(first);
        let (second_rx, _second) = connect(&bus);
        bus.emit(progress(1, 1, 1));
        assert_eq!(events(&first_rx), vec![], "the removed writer gets nothing");
        assert_eq!(events(&second_rx), vec![progress(1, 1, 1)]);
        assert_eq!(bus.writer_count(), 1);
    }

    #[test]
    fn removing_a_job_drops_its_buffered_events_only() {
        let bus = EventBus::new();
        bus.emit(progress(1, 5, 10));
        bus.emit(changed(2));
        assert_eq!(bus.discard_buffered_job(1), 1);
        let (rx, _id) = connect(&bus);
        assert_eq!(events(&rx), vec![changed(2)]);
    }

    #[test]
    fn the_writer_thread_preserves_bytes_and_event_order() {
        let written = Arc::new(Mutex::new(Vec::new()));

        struct Sink(Arc<Mutex<Vec<u8>>>);
        impl Write for Sink {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.0.lock().expect("sink").extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        let bus = EventBus::new();
        let (tx, rx) = sync_channel(WRITER_QUEUE);
        let (writer, _progress) = spawn_writer(Sink(Arc::clone(&written)), rx).expect("writer");
        let id = bus.connect(tx.clone());
        tx.send(Outgoing::Bytes(b"{\"id\":1}\n".to_vec()))
            .expect("server bytes");
        bus.emit(changed(1));

        bus.disconnect(id);
        drop(tx);
        writer.join().expect("writer exits on a closed channel");
        let text = String::from_utf8(written.lock().expect("sink").clone()).expect("utf8");
        assert!(text.starts_with("{\"id\":1}\n"), "{text}");
        assert!(text.contains("\"method\":\"job.changed\""), "{text}");
        assert!(text.ends_with('\n'), "{text}");
    }

    #[test]
    fn a_stalled_writer_does_not_grow_without_bound() {
        let bus = EventBus::new();
        let (tx, rx) = sync_channel(4);
        let id = bus.connect(tx);
        for done in 0..1000 {
            bus.emit(progress(1, done, 1000));
        }
        // The reader is never drained: the writer queue stays capped and the
        // bus drops the overflow instead of buffering every progress tick.
        assert_eq!(rx.try_iter().count(), 4, "the queue filled exactly");
        assert_eq!(bus.writer_count(), 1, "a full queue is not a dead peer");
        bus.disconnect(id);
    }

    #[test]
    fn a_nonblocking_writer_reports_a_full_queue_instead_of_waiting() {
        let (tx, _rx) = sync_channel(1);
        let mut writer = ChannelWriter::nonblocking(tx);
        writer.write_all(b"{\"id\":1}\n").expect("first frame");
        let err = writer.write_all(b"{\"id\":2}\n").expect_err("full queue");
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn the_channel_writer_sends_one_frame_at_a_time() {
        let (tx, rx) = sync_channel(WRITER_QUEUE);
        let mut writer = ChannelWriter::new(tx);
        // The server writes the payload, then the newline, as two calls. An
        // event must not be able to land between them.
        writer.write_all(b"{\"id\":1}").expect("payload");
        assert!(rx.try_recv().is_err(), "no partial frame is exposed");
        writer.write_all(b"\n").expect("newline");
        assert_eq!(
            rx.try_recv().expect("one frame"),
            Outgoing::Bytes(b"{\"id\":1}\n".to_vec())
        );

        writer.write_all(b"tail").expect("partial");
        writer.flush().expect("flush");
        assert_eq!(
            rx.try_recv().expect("flushed tail"),
            Outgoing::Bytes(b"tail".to_vec())
        );
    }
}
