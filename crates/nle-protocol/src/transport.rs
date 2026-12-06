//! Blocking NDJSON transport.
//!
//! There is no async runtime and no socket code here: a [`Client`] owns a
//! reader and a writer and does one request at a time; a [`Server`] reads
//! one line, dispatches it, writes the response, then writes any events the
//! handler produced. That is enough for a stdio or Unix-socket front-end to
//! share a [`Document`] without a second scheduler.
//!
//! Timeouts are not imposed here. The owner of a socket sets
//! `set_read_timeout` before wrapping it in a `BufReader`; a stdio peer waits
//! until it closes.
//!
//! [`Document`]: nle_core::Document

use std::collections::VecDeque;
use std::io::{BufRead, Write};
use std::path::PathBuf;

use nle_core::analysis::Word;
use nle_core::jobs::{ExportPreset, JobExport, JobRecord};
use nle_core::{
    Action, AudioSettings, AudioSource, CanvasPreset, CheckReport, Fit, Project, Seconds,
    VideoSettings,
};
use serde_json::Value;

use crate::call::{
    AnnotationList, Call, Hello, HistoryList, MediaList, Outcome, Reply, SequenceList,
    SequenceReply,
};
use crate::error::{ClientError, ServerError};
use crate::event::Event;
use crate::replies::{AnalysisHash, JobList, JobPruneReply, PlayheadReply, Preview};
use crate::rpc::{Id, Notification, Request, Response, RpcError};

/// The largest accepted NDJSON payload, excluding the trailing newline.
///
/// `project.show` is the largest message; 64 MiB leaves room for a big media
/// pool while still bounding a hostile peer's allocation.
pub const MAX_LINE: usize = 64 * 1024 * 1024;

/// The document operations a server exposes. Implementations live outside
/// this crate (`nile serve`), so the wire crate stays free of project I/O.
pub trait Handler {
    /// Apply one decoded call and return its reply; the method's result shape
    /// is checked by [`Reply::encode`].
    fn handle(&mut self, call: &Call) -> Result<Reply, RpcError>;

    /// Events produced while handling the last **successful** call. The
    /// server writes them after the response; an error reply discards them.
    /// The default is none.
    fn take_events(&mut self) -> Vec<Event> {
        Vec::new()
    }
}

/// Borrowed handlers compose: a caller can keep the real handler and hand
/// `&mut` to a server (and get it back when the server is dropped).
impl<T: Handler + ?Sized> Handler for &mut T {
    fn handle(&mut self, call: &Call) -> Result<Reply, RpcError> {
        (**self).handle(call)
    }

    fn take_events(&mut self) -> Vec<Event> {
        (**self).take_events()
    }
}

/// A blocking request/response client. Request ids start at 1 and increase.
///
/// Events are buffered when they arrive before a response; call
/// [`Client::next_event`] to consume them, including events the server writes
/// after the response.
pub struct Client<R, W> {
    reader: R,
    writer: W,
    next_id: u64,
    events: VecDeque<Event>,
    skipped: usize,
}

/// Optional settings a sequence add/derive carries on the wire.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SequenceSettings {
    /// Frame rate override; absent keeps the default/source rate.
    pub fps: Option<Seconds>,
    /// Picture size override.
    pub video: Option<VideoSettings>,
    /// Named canvas; wins over `video` on the server.
    pub canvas: Option<CanvasPreset>,
    /// Default export tier.
    pub preset: Option<ExportPreset>,
    /// Fit mode.
    pub fit: Option<Fit>,
}

impl<R, W> Client<R, W> {
    /// Wrap a reader and writer (typically both halves of a socket or stdio);
    /// no I/O happens until a call is made.
    pub fn new(reader: R, writer: W) -> Self {
        Self {
            reader,
            writer,
            next_id: 1,
            events: VecDeque::new(),
            skipped: 0,
        }
    }
}

impl<R: BufRead, W: Write> Client<R, W> {
    /// Write one request, flush, read until its response, and decode the
    /// result for `call`. Server events seen on the way are buffered.
    ///
    /// A server error is returned as [`ClientError::Server`] with its code
    /// intact.
    pub fn call(&mut self, call: Call) -> Result<Reply, ClientError> {
        let params = call.params()?;
        let id = Id::from(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        let request = Request::new(id.clone(), call.method(), params);

        let line = serde_json::to_string(&request)?;
        self.writer.write_all(line.as_bytes())?;
        self.writer.write_all(b"\n")?;
        self.writer.flush()?;

        loop {
            let Some(value) = self.read_line()? else {
                return Err(ClientError::Eof);
            };
            match decode_event(&value) {
                Ok(Some(event)) => {
                    self.events.push_back(event);
                    continue;
                }
                // A newer server may send an event this build does not know.
                // Skip it: abandoning the pending response would desync every
                // later call by one reply.
                Err(_) => {
                    self.skipped += 1;
                    continue;
                }
                Ok(None) => {}
            }
            let response: Response =
                serde_json::from_value(value).map_err(|e| ClientError::Decode(e.to_string()))?;
            let response = match response {
                // A null-id error is the server's own parse/invalid-request
                // path; there is no response to match, so surface the error.
                Response::Error { id: None, error } => return Err(ClientError::Server(error)),
                response => response,
            };
            if response.id() != Some(&id) {
                let got = response
                    .id()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| "null".to_string());
                return Err(ClientError::IdMismatch {
                    expected: id.to_string(),
                    got,
                });
            }
            return match response {
                Response::Result { result, .. } => {
                    Reply::decode(&call, result).map_err(|e| ClientError::Decode(e.to_string()))
                }
                Response::Error { error, .. } => Err(ClientError::Server(error)),
            };
        }
    }

    /// How many notifications this client skipped because they did not
    /// decode. A non-zero count after `hello` usually means version skew;
    /// skipping keeps the pending response (and the connection) in sync.
    pub fn skipped(&self) -> usize {
        self.skipped
    }

    /// Events already buffered while waiting for responses. Unlike
    /// [`Client::next_event`], this never reads the stream; a remote UI that
    /// polls its own state can discard them without blocking.
    pub fn drain_buffered_events(&mut self) -> Vec<Event> {
        self.events.drain(..).collect()
    }

    /// The next buffered or incoming event. Blocks until an event arrives or
    /// the peer closes (`Ok(None)`); call it from an event loop, not between
    /// unrelated requests on a live connection.
    ///
    /// Undecodable notifications are skipped and counted, like in
    /// [`Client::call`]. A response with no pending call is an error.
    /// The server writes a response before its events, so after a successful
    /// [`Client::call`] this reads the event lines that followed it.
    pub fn next_event(&mut self) -> Result<Option<Event>, ClientError> {
        loop {
            if let Some(event) = self.events.pop_front() {
                return Ok(Some(event));
            }
            let Some(value) = self.read_line()? else {
                return Ok(None);
            };
            match decode_event(&value) {
                Ok(Some(event)) => return Ok(Some(event)),
                Err(_) => {
                    self.skipped += 1;
                    continue;
                }
                Ok(None) => {
                    return Err(ClientError::Decode(
                        "response without a pending call".to_string(),
                    ));
                }
            }
        }
    }

    fn read_line(&mut self) -> Result<Option<Value>, ClientError> {
        loop {
            let mut line = String::new();
            match read_capped(&mut self.reader, &mut line, MAX_LINE) {
                Ok(0) => return Ok(None),
                Ok(_) => {}
                Err(LineError::TooLong) => return Err(ClientError::LineTooLong),
                Err(LineError::InvalidUtf8) => {
                    return Err(ClientError::Decode("line is not valid UTF-8".to_string()));
                }
                Err(LineError::Io(e)) => return Err(ClientError::Io(e)),
            }
            if line.trim().is_empty() {
                continue;
            }
            return serde_json::from_str(&line)
                .map(Some)
                .map_err(|e| ClientError::Decode(e.to_string()));
        }
    }

    /// Fetch the whole project (`project.show`).
    pub fn show(&mut self) -> Result<Project, ClientError> {
        match self.call(Call::ProjectShow)? {
            Reply::Project(project) => Ok(project),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Fetch protocol and build metadata (`hello`).
    pub fn hello(&mut self) -> Result<Hello, ClientError> {
        match self.call(Call::Hello)? {
            Reply::Hello(hello) => Ok(hello),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Fetch the composite EDL, or one 0-based track's when `track` is set.
    pub fn edl(&mut self, track: Option<usize>) -> Result<String, ClientError> {
        match self.call(Call::TimelineEdl { track })? {
            Reply::Edl(text) => Ok(text),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Preview a batch without writing (`action.preview`); `from` is the
    /// hypothetical undo anchor.
    pub fn preview(
        &mut self,
        base_revision: u64,
        actions: Vec<Action>,
        from: Option<Seconds>,
    ) -> Result<Preview, ClientError> {
        match self.call(Call::ActionPreview {
            base_revision,
            actions,
            from,
        })? {
            Reply::Preview(preview) => Ok(preview),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Run actions as one undo step (`action.apply`).
    pub fn apply(
        &mut self,
        base_revision: u64,
        actions: Vec<Action>,
        from: Option<Seconds>,
    ) -> Result<Outcome, ClientError> {
        outcome(self.call(Call::ActionApply {
            base_revision,
            actions,
            from,
        }))
    }

    /// Undo the active sequence's last change (`undo`).
    pub fn undo(&mut self, base_revision: u64) -> Result<Outcome, ClientError> {
        outcome(self.call(Call::Undo { base_revision }))
    }

    /// Redo the active sequence's last undone change (`redo`).
    pub fn redo(&mut self, base_revision: u64) -> Result<Outcome, ClientError> {
        outcome(self.call(Call::Redo { base_revision }))
    }

    /// Read a sequence's undo/redo log (`history.list`); absent means the
    /// active sequence. A read: no revision bump, save or event.
    pub fn history(&mut self, sequence: Option<u32>) -> Result<HistoryList, ClientError> {
        match self.call(Call::HistoryList { sequence })? {
            Reply::History(list) => Ok(list),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// List every sequence and the active id (`sequence.list`).
    pub fn sequences(&mut self) -> Result<SequenceList, ClientError> {
        match self.call(Call::SequenceList)? {
            Reply::Sequences(list) => Ok(list),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Make `id` the active sequence (`sequence.use`); session state, no
    /// model write.
    pub fn use_sequence(&mut self, id: u32) -> Result<SequenceReply, ClientError> {
        match self.call(Call::SequenceUse { id })? {
            Reply::Sequence(reply) => Ok(reply),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Add an empty sequence (`sequence.add`); a CAS-guarded model write.
    pub fn add_sequence(
        &mut self,
        base_revision: u64,
        name: impl Into<String>,
        fps: Option<Seconds>,
        video: Option<VideoSettings>,
    ) -> Result<SequenceReply, ClientError> {
        self.add_sequence_with_preset(base_revision, name, fps, video, None)
    }

    /// Add an empty sequence with an explicit default export tier.
    pub fn add_sequence_with_preset(
        &mut self,
        base_revision: u64,
        name: impl Into<String>,
        fps: Option<Seconds>,
        video: Option<VideoSettings>,
        preset: Option<ExportPreset>,
    ) -> Result<SequenceReply, ClientError> {
        self.add_sequence_with_settings(
            base_revision,
            name,
            SequenceSettings {
                fps,
                video,
                canvas: None,
                preset,
                fit: None,
            },
        )
    }

    /// Add a sequence with a named output canvas.
    pub fn add_sequence_with_canvas(
        &mut self,
        base_revision: u64,
        name: impl Into<String>,
        fps: Option<Seconds>,
        canvas: CanvasPreset,
        preset: Option<ExportPreset>,
    ) -> Result<SequenceReply, ClientError> {
        self.add_sequence_with_settings(
            base_revision,
            name,
            SequenceSettings {
                fps,
                video: None,
                canvas: Some(canvas),
                preset,
                fit: None,
            },
        )
    }

    /// Add a sequence with the full settings surface (named canvas and fit).
    pub fn add_sequence_with_settings(
        &mut self,
        base_revision: u64,
        name: impl Into<String>,
        settings: SequenceSettings,
    ) -> Result<SequenceReply, ClientError> {
        let SequenceSettings {
            fps,
            video,
            canvas,
            preset,
            fit,
        } = settings;
        match self.call(Call::SequenceAdd {
            base_revision,
            name: name.into(),
            fps,
            video,
            canvas,
            fit,
            preset,
        })? {
            Reply::Sequence(reply) => Ok(reply),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Copy a sequence snapshot into a new sequence (not active).
    pub fn derive_sequence(
        &mut self,
        base_revision: u64,
        from: u32,
        name: impl Into<String>,
        fps: Option<Seconds>,
        video: Option<VideoSettings>,
    ) -> Result<SequenceReply, ClientError> {
        self.derive_sequence_with_settings(
            base_revision,
            from,
            name,
            SequenceSettings {
                fps,
                video,
                canvas: None,
                preset: None,
                fit: None,
            },
        )
    }

    /// Copy a sequence snapshot, overriding the copied default export tier.
    pub fn derive_sequence_with_preset(
        &mut self,
        base_revision: u64,
        from: u32,
        name: impl Into<String>,
        fps: Option<Seconds>,
        video: Option<VideoSettings>,
        preset: Option<ExportPreset>,
    ) -> Result<SequenceReply, ClientError> {
        self.derive_sequence_with_settings(
            base_revision,
            from,
            name,
            SequenceSettings {
                fps,
                video,
                canvas: None,
                preset,
                fit: None,
            },
        )
    }

    /// Copy a sequence snapshot, choosing a named output canvas.
    pub fn derive_sequence_with_canvas(
        &mut self,
        base_revision: u64,
        from: u32,
        name: impl Into<String>,
        fps: Option<Seconds>,
        canvas: CanvasPreset,
        preset: Option<ExportPreset>,
    ) -> Result<SequenceReply, ClientError> {
        self.derive_sequence_with_settings(
            base_revision,
            from,
            name,
            SequenceSettings {
                fps,
                video: None,
                canvas: Some(canvas),
                preset,
                fit: None,
            },
        )
    }

    /// Copy a sequence snapshot with a canvas and fit.
    pub fn derive_sequence_with_settings(
        &mut self,
        base_revision: u64,
        from: u32,
        name: impl Into<String>,
        settings: SequenceSettings,
    ) -> Result<SequenceReply, ClientError> {
        let SequenceSettings {
            fps,
            video,
            canvas,
            preset,
            fit,
        } = settings;
        match self.call(Call::SequenceDerive {
            base_revision,
            from,
            name: name.into(),
            fps,
            video,
            canvas,
            fit,
            preset,
        })? {
            Reply::Sequence(reply) => Ok(reply),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Set a sequence's fit mode.
    pub fn set_fit(
        &mut self,
        base_revision: u64,
        id: u32,
        fit: Fit,
    ) -> Result<SequenceReply, ClientError> {
        match self.call(Call::SequenceFit {
            base_revision,
            id,
            fit,
        })? {
            Reply::Sequence(reply) => Ok(reply),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Set where a sequence's sound comes from.
    pub fn set_audio_source(
        &mut self,
        base_revision: u64,
        id: u32,
        source: AudioSource,
    ) -> Result<SequenceReply, ClientError> {
        match self.call(Call::SequenceAudioSource {
            base_revision,
            id,
            source,
        })? {
            Reply::Sequence(reply) => Ok(reply),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Regenerate a derived sequence from its current source
    /// (`sequence.regenerate`); `force` discards the target's manual edits.
    pub fn regenerate_sequence(
        &mut self,
        base_revision: u64,
        id: u32,
        force: bool,
    ) -> Result<SequenceReply, ClientError> {
        match self.call(Call::SequenceRegenerate {
            base_revision,
            id,
            force,
        })? {
            Reply::Sequence(reply) => Ok(reply),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Set one sequence's default export tier (`sequence.preset`) without
    /// switching the active one.
    pub fn set_preset(
        &mut self,
        base_revision: u64,
        id: u32,
        preset: ExportPreset,
    ) -> Result<SequenceReply, ClientError> {
        match self.call(Call::SequencePreset {
            base_revision,
            id,
            preset,
        })? {
            Reply::Sequence(reply) => Ok(reply),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Set the active sequence's audio-post settings (a model write guarded
    /// by CAS). Returns the affected sequence and the active id.
    pub fn set_audio(
        &mut self,
        base_revision: u64,
        audio: AudioSettings,
    ) -> Result<SequenceReply, ClientError> {
        match self.call(Call::SequenceAudio {
            base_revision,
            audio,
        })? {
            Reply::Sequence(reply) => Ok(reply),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Summarize the shared media pool (`media.list`).
    pub fn media_list(&mut self) -> Result<MediaList, ClientError> {
        match self.call(Call::MediaList)? {
            Reply::Media(media) => Ok(media),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Probe and add `paths` to the shared media pool (`media.add`).
    pub fn add_media(
        &mut self,
        base_revision: u64,
        paths: Vec<PathBuf>,
    ) -> Result<MediaList, ClientError> {
        match self.call(Call::MediaAdd {
            base_revision,
            paths,
        })? {
            Reply::Media(media) => Ok(media),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// List one sequence's annotations (`annotation.list`); absent means the
    /// active sequence.
    pub fn annotations(&mut self, sequence: Option<u32>) -> Result<AnnotationList, ClientError> {
        match self.call(Call::AnnotationList { sequence })? {
            Reply::Annotations(list) => Ok(list),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Check a render report against the sequence's expectations. `report` is
    /// the exported video or its `.report.json` sidecar; the server requires
    /// an absolute path.
    pub fn checks(
        &mut self,
        report: PathBuf,
        sequence: Option<u32>,
        ids: Vec<u32>,
    ) -> Result<CheckReport, ClientError> {
        match self.call(Call::AnnotationCheck {
            report,
            sequence,
            id: ids,
        })? {
            Reply::Checks(checks) => Ok(checks),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Move the shared playhead (`playhead.set`) and return where it landed.
    pub fn set_playhead(&mut self, at: Seconds) -> Result<PlayheadReply, ClientError> {
        match self.call(Call::PlayheadSet { at })? {
            Reply::Playhead(reply) => Ok(reply),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Store a transcript for `asset` and return its content address.
    pub fn add_transcript(
        &mut self,
        asset: u32,
        words: Vec<Word>,
    ) -> Result<AnalysisHash, ClientError> {
        match self.call(Call::AnalysisAdd { asset, words })? {
            Reply::Analysis(hash) => Ok(hash),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Queue a durable export of `sequence` at `base_revision`. The server
    /// snapshots the project, so later edits do not change this render.
    pub fn submit_job(
        &mut self,
        base_revision: u64,
        output: PathBuf,
        sequence: u32,
        export: JobExport,
    ) -> Result<JobRecord, ClientError> {
        match self.call(Call::JobSubmit {
            base_revision,
            output,
            sequence,
            export,
        })? {
            Reply::Job(job) => Ok(job),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// List every durable job, oldest first (`job.list`).
    pub fn jobs(&mut self) -> Result<JobList, ClientError> {
        match self.call(Call::JobList)? {
            Reply::Jobs(jobs) => Ok(jobs),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Fetch one durable job by id (`job.get`).
    pub fn job(&mut self, id: u64) -> Result<JobRecord, ClientError> {
        match self.call(Call::JobGet { id })? {
            Reply::Job(job) => Ok(job),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Cancel a queued job or kill the running export. Returns the record as
    /// of the call; a running job may still report `running` until its child
    /// has died.
    pub fn cancel_job(&mut self, id: u64) -> Result<JobRecord, ClientError> {
        match self.call(Call::JobCancel { id })? {
            Reply::Job(job) => Ok(job),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Delete a terminal job's record and snapshot; returns the record that
    /// was removed. A queued/running or unknown job is a server error.
    pub fn remove_job(&mut self, id: u64) -> Result<JobRecord, ClientError> {
        match self.call(Call::JobRemove { id })? {
            Reply::Job(job) => Ok(job),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Retention: keep the newest `keep` terminal jobs and delete the rest
    /// (further limited to jobs older than `older_than_days`, when set).
    /// Queued/running jobs are never pruned; the reply names the removed ids.
    pub fn prune_jobs(
        &mut self,
        keep: u64,
        older_than_days: Option<u64>,
    ) -> Result<JobPruneReply, ClientError> {
        match self.call(Call::JobPrune {
            keep,
            older_than_days,
        })? {
            Reply::Pruned(reply) => Ok(reply),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }
}

fn outcome(reply: Result<Reply, ClientError>) -> Result<Outcome, ClientError> {
    match reply? {
        Reply::Outcome(outcome) => Ok(outcome),
        other => Err(ClientError::UnexpectedReply(other.kind())),
    }
}

fn is_notification(value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    object.contains_key("method") && matches!(object.get("id"), None | Some(Value::Null))
}

/// Decode a notification, or return `None` when the value is not one.
fn decode_event(value: &Value) -> Result<Option<Event>, ClientError> {
    if !is_notification(value) {
        return Ok(None);
    }
    let notification: Notification = serde_json::from_value(value.clone())
        .map_err(|e| ClientError::Decode(format!("bad event envelope: {e}")))?;
    let event = Event::from_notification(notification)
        .map_err(|e| ClientError::Decode(format!("bad event: {e}")))?;
    Ok(Some(event))
}

/// A single-threaded serve loop. One request is handled at a time, in the
/// order it arrives; the response is flushed before its events so a
/// request/response client never deadlocks.
pub struct Server<R, W, H> {
    reader: R,
    writer: W,
    handler: H,
}

impl<R, W, H> Server<R, W, H> {
    /// Wrap a reader, writer and handler; call [`Server::serve`] to run.
    pub fn new(reader: R, writer: W, handler: H) -> Self {
        Self {
            reader,
            writer,
            handler,
        }
    }

    /// Recover the reader, writer and handler the server was built from.
    pub fn into_inner(self) -> (R, W, H) {
        (self.reader, self.writer, self.handler)
    }
}

impl<R: BufRead, W: Write, H: Handler> Server<R, W, H> {
    /// Serve until EOF.
    ///
    /// A malformed line or a handler error becomes an error *response*; only
    /// a broken read/write or an over-cap line ends the loop. A successful
    /// reply is written before its events; a failed call writes only its
    /// error. A JSON-RPC notification (no id) is ignored, as the spec
    /// requires; batches are not supported.
    pub fn serve(&mut self) -> Result<(), ServerError> {
        let mut line = String::new();
        loop {
            match read_capped(&mut self.reader, &mut line, MAX_LINE) {
                Ok(0) => return Ok(()),
                Ok(_) => {}
                Err(LineError::TooLong) => return Err(ServerError::LineTooLong),
                Err(LineError::InvalidUtf8) => {
                    let response = Response::Error {
                        id: None,
                        error: RpcError::parse_error("line is not valid UTF-8"),
                    };
                    self.write_value(&response)?;
                    continue;
                }
                Err(LineError::Io(e)) => return Err(ServerError::Io(e)),
            }
            if line.trim().is_empty() {
                continue;
            }
            let response = self.handle_line(&line);
            let success = matches!(&response, Some(Response::Result { .. }));
            // Drain on every path so stale events cannot leak into a later
            // reply. Events belong to a successful call: an error response
            // (or an ignored notification) drops them.
            let events = self.handler.take_events();
            if let Some(response) = response {
                self.write_value(&response)?;
                if success {
                    for event in events {
                        let notification = event.notification().map_err(ServerError::Encode)?;
                        self.write_value(&notification)?;
                    }
                }
            }
        }
    }

    /// Handle one wire line without any I/O, returning `None` for a
    /// notification (which must not be answered). Public for embedding (a
    /// future multiplexer) and for deterministic tests. Events are drained by
    /// [`Server::serve`], not here.
    pub fn handle_line(&mut self, line: &str) -> Option<Response> {
        let value: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(e) => {
                return Some(Response::Error {
                    id: None,
                    error: RpcError::parse_error(e.to_string()),
                });
            }
        };
        if is_notification(&value) {
            return None;
        }
        // The id is echoed even when the rest of the request is invalid, so
        // the client can match the failure to its call.
        let id = value
            .get("id")
            .and_then(|value| serde_json::from_value::<Id>(value.clone()).ok());
        let request: Request = match serde_json::from_value(value) {
            Ok(request) => request,
            Err(e) => {
                return Some(Response::Error {
                    id,
                    error: RpcError::invalid_request(e.to_string()),
                });
            }
        };
        let call = match Call::decode(&request.method, request.params) {
            Ok(call) => call,
            Err(error) => {
                return Some(Response::Error {
                    id: Some(request.id),
                    error,
                });
            }
        };
        match self.handler.handle(&call) {
            Ok(reply) => match reply.encode(&call) {
                Ok(result) => Some(Response::Result {
                    id: request.id,
                    result,
                }),
                Err(error) => Some(Response::Error {
                    id: Some(request.id),
                    error,
                }),
            },
            Err(error) => Some(Response::Error {
                id: Some(request.id),
                error,
            }),
        }
    }

    fn write_value<T: serde::Serialize>(&mut self, value: &T) -> Result<(), ServerError> {
        let text = serde_json::to_string(value).map_err(ServerError::Encode)?;
        self.writer.write_all(text.as_bytes())?;
        self.writer.write_all(b"\n")?;
        self.writer.flush()?;
        Ok(())
    }
}

/// Why a capped NDJSON line read failed.
#[derive(Debug)]
pub enum LineError {
    /// The underlying reader failed.
    Io(std::io::Error),
    /// The line's payload exceeded the caller's cap.
    TooLong,
    /// The line was not valid UTF-8.
    InvalidUtf8,
}

/// Read one line with a bounded allocation. `cap` counts the payload, not
/// the trailing newline.
///
/// `BufRead::read_line` itself has no cap, so this fills from `fill_buf` and
/// stops at `cap + 1` bytes. The extra byte distinguishes "exactly at the
/// cap, no newline yet" from "one byte over". The returned count includes a
/// trailing newline; `Ok(0)` is EOF.
///
/// The server/client transport uses this for its wire frames; a front-end
/// that speaks the same NDJSON envelope (for example `nile mcp`) shares it
/// rather than carrying a second capped reader.
pub fn read_capped<R: BufRead>(
    reader: &mut R,
    line: &mut String,
    cap: usize,
) -> Result<usize, LineError> {
    line.clear();
    let mut bytes = Vec::new();
    loop {
        let buf = reader.fill_buf().map_err(LineError::Io)?;
        if buf.is_empty() {
            break;
        }
        let newline = buf.iter().position(|&b| b == b'\n');
        let want = newline.map_or(buf.len(), |i| i + 1);
        let take = want.min((cap + 1).saturating_sub(bytes.len()));
        if take == 0 {
            return Err(LineError::TooLong);
        }
        let ended = newline.is_some_and(|i| take == i + 1);
        bytes.extend_from_slice(&buf[..take]);
        reader.consume(take);
        if ended {
            break;
        }
        if bytes.len() > cap {
            return Err(LineError::TooLong);
        }
    }
    if bytes.is_empty() {
        return Ok(0);
    }
    let payload = if bytes.last() == Some(&b'\n') {
        bytes.len() - 1
    } else {
        bytes.len()
    };
    if payload > cap {
        return Err(LineError::TooLong);
    }
    *line = String::from_utf8(bytes).map_err(|_| LineError::InvalidUtf8)?;
    Ok(line.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn the_line_cap_accepts_the_limit_and_rejects_one_more() {
        let mut line = String::new();
        let mut ok = Cursor::new(b"12345678\n".to_vec());
        assert!(read_capped(&mut ok, &mut line, 8).is_ok());
        assert_eq!(line, "12345678\n");

        let mut over = Cursor::new(b"123456789\n".to_vec());
        assert!(matches!(
            read_capped(&mut over, &mut line, 8),
            Err(LineError::TooLong)
        ));

        let mut exact_no_newline = Cursor::new(b"12345678".to_vec());
        assert!(read_capped(&mut exact_no_newline, &mut line, 8).is_ok());
    }

    #[test]
    fn invalid_utf8_is_a_line_error_not_an_io_error() {
        let mut line = String::new();
        let mut bad = Cursor::new(vec![0xff, b'\n']);
        assert!(matches!(
            read_capped(&mut bad, &mut line, 8),
            Err(LineError::InvalidUtf8)
        ));
    }

    #[test]
    fn a_notification_is_a_method_without_an_id() {
        assert!(is_notification(&serde_json::json!({
            "jsonrpc": "2.0", "method": "project.show"
        })));
        assert!(is_notification(&serde_json::json!({
            "jsonrpc": "2.0", "method": "project.show", "id": null
        })));
        assert!(!is_notification(&serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "project.show"
        })));
    }
}
