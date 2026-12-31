//! `nile serve --stdio`: the protocol handler over a loaded project.
//!
//! The server state is a [`Session`] — project, history, register, and path —
//! plus the queued events and the read-only poison. Every action mutation
//! goes through [`ServeHandler::apply`], so compare-and-swap, the edit,
//! playhead conversion, persistence, and event emission cannot drift between
//! `action.apply` and the dedicated `undo`/`redo` aliases. Sequence and media
//! writes are separate model paths, but they use the same writeability,
//! revision and save/poison helpers; a failed save, or a handler that panicked
//! with the shared lock held, poisons every later project mutation (including
//! `job.submit`) while reads continue.
//!
//! stdout is the protocol channel. Nothing here may `say!` or print; errors
//! leave through the JSON-RPC response, and `main` sends command failures to
//! stderr.

use std::io::{self, BufReader};
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};

use crate::log;

use nle_core::Action;
use nle_core::edit::Actor;
use nle_protocol::{Call, Event, Handler, Hello, Reply, RpcError, Server};

use crate::jobs::JobQueue;
use crate::session::Session;
#[cfg(unix)]
use crate::session::lock::{Owner, SessionLock};

mod actions;
mod analysis;
mod events;
mod history;
mod intents;
mod jobs;
mod media;
mod perception;
mod sequences;
mod state;
mod transcribe;
mod transport;

pub(crate) use analysis::AnalyzerAllowlist;

pub(crate) use events::{EventBus, new_bus};

pub(crate) use transport::{FRAME_POLL, FrameDeadline, PARTIAL_FRAME_DEADLINE, StdinPump};
#[cfg(unix)]
use transport::{bind_socket, serve_bound};

/// Serve the project over the per-project Unix socket, or stdin/stdout when
/// `--stdio` is set. The socket is the default so a TUI and an agent can
/// share one writer; the stdio mode is for pipes and tests.
///
/// Both modes take `serve.lock` **before** the handler exists, so a second
/// server cannot recover jobs or start a dispatcher just to fail later.
/// `--no-lock` is the stdio-only opt-out for a harness that owns the project
/// directory; without it, a second stdio server is refused like a socket one.
pub(crate) fn cmd_serve(project_path: &Path, stdio: bool, no_lock: bool) -> Result<()> {
    if stdio {
        // Hold the guard for the whole pipe session. On non-Unix there is no
        // lock support; the socket path is Unix-only anyway.
        #[cfg(unix)]
        let _lock = if no_lock {
            None
        } else {
            Some(SessionLock::acquire(project_path, Owner::Serve)?)
        };
        #[cfg(not(unix))]
        let _ = no_lock;
        let mut handler = build_handler(project_path)?;
        let bus = Arc::clone(&handler.bus);
        let (sender, receiver) = std::sync::mpsc::sync_channel(events::WRITER_QUEUE);
        let (writer, progress) =
            events::spawn_writer(io::stdout(), receiver).context("spawn the stdout writer")?;
        let id = bus.connect(sender.clone());
        handler.ownership.client = Some(id);
        // Same partial-frame policy as a socket connection: the pump makes
        // stdin pollable, so a frame with no newline cannot wedge the process.
        let reader = BufReader::new(FrameDeadline::new(
            StdinPump::spawn()?,
            PARTIAL_FRAME_DEADLINE,
            FRAME_POLL,
        ));
        let mut server = Server::new(reader, events::ChannelWriter::nonblocking(sender), handler);
        let result = server.serve();
        // Close the channel before dropping the bus registration so the
        // writer thread drains what is already queued and then exits.
        drop(server);
        bus.disconnect(id);
        // A full queue means the peer stopped draining stdout, so the writer
        // may be blocked in `write_all`; joining would wedge the process.
        // A large reply can block `write_all` while the queue is still empty
        // (for example after EOF or a partial frame), so wait while flushed
        // bytes keep advancing and detach only after a stalled grace period.
        // Process exit reclaims the detached thread.
        let stalled = matches!(
            &result,
            Err(nle_protocol::ServerError::Io(e)) if e.kind() == io::ErrorKind::WouldBlock
        );
        if stalled {
            drop(writer);
        } else if !events::drain_writer(writer, &progress, events::STDIO_WRITER_DRAIN) {
            log::line("stdio writer made no progress before the shutdown deadline; detaching it");
        }
        match result {
            Ok(()) => {}
            Err(nle_protocol::ServerError::Io(e)) if e.kind() == io::ErrorKind::TimedOut => {
                log::line(&format!(
                    "stdio connection closed: partial frame exceeded \
                     {PARTIAL_FRAME_DEADLINE:?} without a newline"
                ));
            }
            Err(nle_protocol::ServerError::Io(e)) if e.kind() == io::ErrorKind::WouldBlock => {
                log::line(&format!("stdio connection closed: {}", e));
            }
            Err(e) => return Err(e).context("serve the project protocol"),
        }
        return Ok(());
    }
    #[cfg(unix)]
    {
        let bound = bind_socket(project_path)?;
        let handler = build_handler(project_path)?;
        serve_bound(bound, handler)
    }
    #[cfg(not(unix))]
    {
        anyhow::bail!("socket serving is Unix-only; use --stdio")
    }
}

/// Load the session and start its queue. Only called once the socket is ours
/// (or immediately for `--stdio`).
pub(crate) fn build_handler(project_path: &Path) -> Result<ServeHandler> {
    // Load first: a project this build cannot read must not recover or
    // dispatch the job store on its way to the error.
    let mut session = Session::load(project_path)?;
    session.set_actor(Actor::Agent("nile-serve".into()));
    // Validate configuration before the queue recovers or dispatches.
    let analyzers = AnalyzerAllowlist::from_env().context("read NILE_ANALYZER_ALLOW")?;
    let register_owner = session.has_register().then_some(0);
    let bus = new_bus();
    let jobs = JobQueue::start_on(project_path, Arc::clone(&bus)).context("open the job queue")?;
    Ok(ServeHandler {
        session,
        events: Vec::new(),
        poisoned: None,
        jobs,
        ownership: SessionOwnership {
            register_owner,
            ..SessionOwnership::default()
        },
        bus,
        analyzers,
    })
}

/// Load the session with a read-only job view. `nile mcp` exposes
/// `job.list`/`job.get` but must not dispatch queued renders or flip a
/// crashed `running` record: that is `nile serve`'s ownership.
pub(crate) fn build_read_only_handler(project_path: &Path) -> Result<ServeHandler> {
    let mut session = Session::load(project_path)?;
    session.set_actor(Actor::Agent("nile-serve".into()));
    let analyzers = AnalyzerAllowlist::from_env().context("read NILE_ANALYZER_ALLOW")?;
    let bus = new_bus();
    let register_owner = session.has_register().then_some(0);
    let jobs =
        JobQueue::read_only_on(project_path, Arc::clone(&bus)).context("open the job store")?;
    Ok(ServeHandler {
        session,
        events: Vec::new(),
        poisoned: None,
        jobs,
        ownership: SessionOwnership {
            client: Some(1),
            register_owner,
            ..SessionOwnership::default()
        },
        bus,
        analyzers,
    })
}

/// Cross-call ownership for the shared handler. `client` is stamped for the
/// current call under the mutex; the two owners are process-wide state.
#[derive(Debug, Default)]
pub(crate) struct SessionOwnership {
    /// This connection's server-issued id.
    pub(crate) client: Option<u64>,
    /// The client that last filled the yank register.
    pub(crate) register_owner: Option<u64>,
    /// The client that last moved the shared playhead.
    pub(crate) anchor_owner: Option<u64>,
}

/// The live server state. One instance serves one project; socket
/// connections share it behind a mutex, stdio owns it for the one pipe.
pub(crate) struct ServeHandler {
    pub(crate) session: Session,
    pub(crate) events: Vec<Event>,
    pub(crate) poisoned: Option<String>,
    /// The durable job queue this server owns. `nile serve` is the only
    /// process that writes it, so no file lock is needed here.
    pub(crate) jobs: std::sync::Arc<JobQueue>,
    /// This connection's id and the cross-call owners. Per-connection ids are
    /// set by `ConnectionHandler` (socket) or at stdio startup.
    pub(crate) ownership: SessionOwnership,
    /// Live worker-event fan-out. The queue holds the same `Arc`, so a render
    /// thread can reach this handler's connections without holding its lock.
    pub(crate) bus: Arc<EventBus>,
    /// External analyzers a remote client may name, frozen at startup. The
    /// bundled analyzer is always available without an entry.
    pub(crate) analyzers: AnalyzerAllowlist,
}

impl ServeHandler {
    /// The handshake: live revision, undo depth and active sequence. Kept
    /// apart so `handle`'s match stays under the complexity ratchet.
    fn hello(&self) -> Reply {
        Reply::Hello(
            Hello::new(
                self.session.revision(),
                self.session.depth() as u64,
                self.session.project().active_id(),
            )
            .with_ownership(
                self.ownership.client,
                self.ownership.register_owner,
                self.ownership.anchor_owner,
                self.poisoned.clone(),
            ),
        )
    }
}

impl Handler for ServeHandler {
    fn handle(&mut self, call: &Call) -> Result<Reply, RpcError> {
        self.refresh_foreign();
        match call {
            Call::Hello => Ok(self.hello()),
            Call::ProjectShow => Ok(Reply::Project(self.session.project().clone())),
            Call::TimelineEdl { track } => self.edl(*track),
            Call::ActionPreview {
                base_revision,
                actions,
                from,
            } => self.preview(*base_revision, actions, *from),
            Call::ActionApply {
                base_revision,
                actions,
                from,
            } => self.apply(*base_revision, actions, *from),
            Call::Undo { base_revision } => self.apply(*base_revision, &[Action::Undo], None),
            Call::Redo { base_revision } => self.apply(*base_revision, &[Action::Redo], None),
            Call::HistoryList { sequence } => self.history_list(*sequence),
            Call::SequenceList => self.sequence_list(),
            Call::SequenceUse { id } => self.sequence_use(*id),
            Call::SequenceAdd {
                base_revision,
                name,
                fps,
                video,
                canvas,
                fit,
                preset,
            } => {
                let video = canvas
                    .map(nle_core::CanvasPreset::size)
                    .or_else(|| video.clone());
                self.sequence_add(*base_revision, name, *fps, video, *preset, *fit)
            }
            Call::SequenceDerive {
                base_revision,
                from,
                name,
                fps,
                video,
                canvas,
                fit,
                preset,
            } => {
                let video = canvas
                    .map(nle_core::CanvasPreset::size)
                    .or_else(|| video.clone());
                self.sequence_derive(*base_revision, *from, name, *fps, video, *preset, *fit)
            }
            Call::SequenceRegenerate {
                base_revision,
                id,
                force,
                preset,
                inherit,
            } => self.sequence_regenerate(*base_revision, *id, *force, *preset, *inherit),
            Call::SequenceAudio {
                base_revision,
                audio,
            } => self.sequence_audio(*base_revision, *audio),
            Call::SequencePreset {
                base_revision,
                id,
                preset,
                inherit,
            } => self.sequence_preset(*base_revision, *id, *preset, *inherit),
            Call::SequenceFit {
                base_revision,
                id,
                fit,
            } => self.sequence_fit(*base_revision, *id, *fit),
            Call::SequenceAudioSource {
                base_revision,
                id,
                source,
            } => self.sequence_audio_source(*base_revision, *id, *source),
            Call::MediaList => Ok(Reply::Media(self.media_list())),
            Call::MediaAdd {
                base_revision,
                paths,
            } => self.media_add(*base_revision, paths),
            Call::PlayheadSet { at } => self.playhead_set(*at),
            Call::AnnotationList { sequence } => self.annotation_list(*sequence),
            Call::AnnotationCheck {
                report,
                sequence,
                id,
            } => self.annotation_check(report, *sequence, id),
            Call::AnalysisAdd { asset, words } => self.analysis_add(*asset, words.clone()),
            // A direct stdio server has one connection by construction, so
            // running the job under its own lock is the whole session. Socket
            // mode intercepts these two calls in `ConnectionHandler` and drops
            // the shared lock before `run`.
            Call::AnalysisDetect { .. } | Call::AnalysisAudio { .. } | Call::AnalysisRun { .. } => {
                match self.prepare_analysis(call)? {
                    Some(job) => job.run(),
                    None => unreachable!("only detect/audio/run prepare an analysis job"),
                }
            }
            Call::AnalysisList { kind } => self.analysis_list(*kind),
            Call::AnalysisGet { hash } => self.analysis_get(hash),
            Call::LookSheet { .. }
            | Call::ListenTranscript { .. }
            | Call::ListenLevels { .. }
            | Call::ExpectationCatalog
            | Call::ExpectationCheck { .. } => self.perception_call(call),
            // The shared `transcribe` run is heavy (ffmpeg + Python); socket
            // mode intercepts it and drops the lock before `run`.
            Call::Transcribe { .. } => match self.prepare_transcribe(call)? {
                Some(job) => job.run(),
                None => unreachable!("only a transcribe call prepares a transcribe job"),
            },
            Call::JobSubmit { .. }
            | Call::JobList
            | Call::JobGet { .. }
            | Call::JobCancel { .. }
            | Call::JobRemove { .. }
            | Call::JobPrune { .. } => self.job_call(call),
            Call::IntentList { sequence } => self.intent_list(*sequence),
            Call::IntentGet { id } => self.intent_get(*id),
            Call::IntentPropose {
                expert,
                expert_version,
                sequence,
                title,
                brief,
                scope,
                sequence_plan,
                payload,
                actions,
                expectations,
                alternate,
                artifacts,
                base_revision,
            } => self.intent_propose(
                expert,
                expert_version,
                *sequence,
                title,
                brief,
                scope.clone(),
                sequence_plan.clone(),
                payload.clone(),
                actions.clone(),
                expectations.clone(),
                alternate.as_deref().cloned(),
                artifacts.clone(),
                *base_revision,
            ),
            Call::IntentPreview { id } => self.intent_preview(*id),
            Call::IntentApprove { id, by } => self.intent_approve(*id, by.clone()),
            Call::IntentSkip {
                id,
                by,
                policy,
                reason,
            } => self.intent_skip(*id, by.clone(), policy.clone(), reason),
            Call::IntentReject { id, by, reason } => self.intent_reject(*id, by.clone(), reason),
            Call::IntentAnnotate { id, by, note } => self.intent_annotate(*id, by.clone(), note),
            Call::IntentApply { id, base_revision } => self.intent_apply(*id, *base_revision),
        }
    }

    fn take_events(&mut self) -> Vec<Event> {
        // Request-path events for this call's reply (project/playhead/
        // sequence changes); worker events travel only through the bus.
        std::mem::take(&mut self.events)
    }
}

#[cfg(test)]
mod tests;
