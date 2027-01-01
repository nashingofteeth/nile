//! The terminal dashboard: timeline visualization, vim keys, live playhead.
//!
//! Input model: a small vim. Counts work (`3l` = seek 3s), `gg`/`G` jump to
//! ends, `j`/`k` walk cut points, `w`/`b` walk clip starts, `:` opens a
//! command line. Playback keys are sent to mpv; state flows back through
//! the reader thread and is rendered on the next tick (~20fps redraw).

use nle_store::prelude::*;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

// Tests drive the handlers with real key events; the dump path in `run` has
// its own imports, so these stay test-only here.
#[cfg(test)]
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
#[cfg(test)]
use nle_core::Clip;
#[cfg(test)]
use nle_core::action;
#[cfg(test)]
use nle_core::expect::CheckResult;
#[cfg(test)]
use nle_core::timeline::{Segment as TimelineSegment, TransitionKind};

use nle_core::jobs::JobRecord;
use nle_core::timeline::Track;
use nle_core::{Histories, History, Project, frame_of};

use crate::session::Session;

use crate::filmstrip::{Filmstrip, FilmstripKey};
use crate::mpv::{Mpv, PlaybackState};
use crate::thumbnails::Thumbnail;
use crate::waveform::Waveform;

mod helpers;
mod motion;
mod panels;
mod persist;
mod run;
mod settings;
mod state;
mod view_state;

pub(crate) use run::{dump, lock_live_tui, run};

pub(crate) use helpers::{
    adjustment_under, clamp_fx_sel, clip_ending_at, clip_location, fx_state, fx_state_mut,
    fx_target, fx_target_by_id, is_effect_keys, is_fx, is_history, is_intents, is_jobs, is_markers,
    is_pool, is_sequences, is_settings, is_transcript, pool_pos, pool_resume, pool_sel,
    remember_pool, set_fx_form, set_fx_sel, set_pool_pos, set_pool_sel,
};
#[cfg(test)]
pub(crate) use helpers::{clip_by_id, fx_clip};
pub(crate) use persist::{
    adopt_remote_change, forget_missing_assets, persist_playhead, playhead_moved, reload_project,
    watch_foreign,
};
#[cfg(test)]
pub(crate) use run::{dump_with_dir, enable_live_monitor};
use state::{
    CheckMark, EffectKeysState, ExtendState, FieldKind, FxField, FxForm, FxState, HistoryState,
    IntentsState, JobsState, MarkersState, Nudge, Pending, PoolMarks, PoolState, SequencesState,
    SettingsState, TranscriptState, TransitionFocus, TransitionForm, VisualState,
};

use motion::{TimelineView, Viewport, fmt_timecode, gap_under, secs, snap_to_cut, snap_to_frame};
use nle_core::time::secs_f64;

// ------------------------------------------------------------ cut motions

mod croc;
mod history;
mod import_picker;
mod intent;
mod jobs;
mod sequences;

use croc::{CrocAct, CrocState};
use jobs::{
    FilmstripJob, ImportJob, Job, KeyframeJob, PreviewJob, PreviewProgress, StillJob, ThumbnailJob,
    WaveJob, start_filmstrips,
};
#[cfg(test)]
pub(crate) use jobs::{poll_job, poll_preview};

// ------------------------------------------------------------ app state

#[derive(Debug, Clone, PartialEq)]
pub enum Mode {
    Normal,
    Visual(VisualState),
    Command(String),
    Extend(ExtendState),
    Pool(PoolState),
    Fx(FxState),
    Transition(TransitionForm),
    Jobs(JobsState),
    History(HistoryState),
    Intents(IntentsState),
    Sequences(SequencesState),
    Markers(MarkersState),
    Settings(SettingsState),
    EffectKeys(EffectKeysState),
    Transcript(TranscriptState),
}

/// A session file's identity as we last saw it: modification time, length,
/// and (on Unix) the inode. Atomic saves rename a fresh temp file into
/// place, so the inode changes even when the filesystem's mtime
/// granularity is coarser than the write — an mtime-only watch can miss a
/// foreign write that lands in the same tick.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Stamp {
    mtime: Option<SystemTime>,
    len: u64,
    ino: u64,
}

fn stamp(path: &std::path::Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    let ino = {
        use std::os::unix::fs::MetadataExt;
        meta.ino()
    };
    #[cfg(not(unix))]
    let ino = 0;
    Some(Stamp {
        mtime: meta.modified().ok(),
        len: meta.len(),
        ino,
    })
}

fn sidecar_name(path: &std::path::Path, fallback: &str) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(fallback)
        .to_string()
}

/// The files a session shares with the shell — `nile.json`, its current and
/// legacy adjacent undo sidecars, and the current and legacy yank registers —
/// and how we last saw them. A foreign stamp means a shell command got there
/// first.
#[derive(Debug, Default)]
struct Seen {
    project: Option<Stamp>,
    history: Option<Stamp>,
    legacy_history: Option<Stamp>,
    register: Option<Stamp>,
    legacy_register: Option<Stamp>,
}

/// TUI-only cursor/view state restored when a failed save rolls the Session
/// project back to its last-saved baseline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct UiSnapshot {
    active_track: usize,
    playhead: f64,
    timeline_view: TimelineView,
}

pub struct App {
    pub project: Session,
    pub mode: Mode,
    /// Playhead in seconds (from mpv; EDL time == timeline time).
    pub playhead: f64,
    /// Pending vim count ("3" in `3l`).
    pub count: Option<u32>,
    /// Pending two-key sequence.
    pub pending: Pending,
    /// Undo/redo stack of edit batches (session-only).
    pub reload_requested: bool,
    pub quit: bool,
    pub message: String,
    /// Test-only count of message writes; `set_message` is the one writer.
    #[cfg(test)]
    pub(crate) notice_writes: usize,
    /// The `:` line was opened from the pool. `Some` carries the exact panel
    /// state: leaving the line normally hands the monitor back to the timeline
    /// (`leave_pool_command`), while a view-only command (`:filmstrip`) returns
    /// to the same panel (`restore_pool_command`) — no reload, no clobbered
    /// notice.
    command_from_pool: Option<PoolState>,
    /// The monitor currently holds the pool's raw file (set by
    /// `load_pool_preview`, cleared when the timeline EDL is loaded). While an
    /// async EDL reload is in flight the mode is already Normal, so this keeps
    /// `sync` from mapping the pooled clock onto the timeline playhead.
    pool_on_monitor: bool,
    /// After closing the pool, the timeline EDL is loaded at this position.
    /// Keep ignoring mpv's old pooled clock until the new file reports it.
    pool_handoff: Option<f64>,
    /// Pause state to apply once the post-pool timeline EDL is loaded.
    pending_pause: Option<bool>,
    // synced from mpv every tick
    pub paused: bool,
    pub loaded: bool,
    pub dead: bool,
    /// mpv reached the end of the timeline (playthrough, or seek past the
    /// last frame) — the two-endings contract: EOF renders flush at the
    /// border, the last-frame position renders where it actually is.
    pub eof: bool,
    pub mpv_error: Option<String>,
    pub exit_message: Option<String>,
    /// Remembered pool state so reopening the panel returns to the same
    /// asset and preview clock. Sticky UI state, not panel state (whether the
    /// panel is open is `Mode::Pool`).
    last_pool_sel: usize,
    last_pool_pos: f64,
    last_pool_asset: Option<u32>,
    /// Source marks for pooled assets, keyed by asset id.
    pub(crate) pool_marks: BTreeMap<u32, PoolMarks>,
    /// The last `:annotation check` verdicts, keyed by sequence and then
    /// annotation id. A report describes one render of one sequence, so a
    /// reload drops them all and an edit drops only the sequence it changed;
    /// switching sequences keeps both maps, so returning to one shows its
    /// marks again.
    pub(crate) checks: BTreeMap<u32, BTreeMap<u32, CheckMark>>,
    /// Where the import picker last opened (session-only). Falls back to the
    /// selected asset's folder, then the project directory.
    pub(crate) last_import_dir: Option<PathBuf>,
    /// `a` asked for the import picker; the event loop owns the terminal and
    /// performs the suspend/run/restore handoff.
    pub(crate) pending_import_picker: bool,
    /// The background media import, if one is probing.
    import_job: Option<ImportJob>,
    /// The scale form's aspect lock is sticky across forms and edits and on by
    /// default; turning it off keeps later scale forms unlocked.
    fx_scale_lock: bool,
    /// Which track edits and navigation act on. Clamped via `active()`.
    pub active_track: usize,
    /// The track whose timeline row started the current mouse drag (`None`
    /// between gestures), so a failed press or stray release cannot mutate a
    /// previous Visual range.
    pub(crate) mouse_drag: Option<usize>,
    /// Horizontal timeline view (session-only). `zoom == 1` fits.
    pub(crate) timeline_view: TimelineView,
    /// Last known timeline bar width: usable columns for zoom limits and
    /// keeping the playhead in view.
    timeline_width: u16,
    /// The background render/import, if one is running.
    job: Option<Job>,
    /// Cached peak arrays for the waveform strip, by asset id.
    pub(crate) waveforms: HashMap<u32, Waveform>,
    /// Assets whose waveform decode already failed: don't respawn ffmpeg on
    /// every preview rebuild (a corrupt file fails the same way each time).
    pub(crate) waveform_failed: std::collections::HashSet<u32>,
    /// The waveform decode worker, if one is running.
    wave_job: Option<WaveJob>,
    /// Cached keyframe timestamps for the pool preview, by asset id.
    pub(crate) keyframes: HashMap<u32, Vec<f64>>,
    /// The keyframe probe, if one is running.
    keyframe_job: Option<KeyframeJob>,
    /// Cached asset thumbnails for the pool preview, by asset id.
    pub(crate) thumbnails: HashMap<u32, Thumbnail>,
    /// The thumbnail extractor, if one is running.
    thumb_job: Option<ThumbnailJob>,
    /// Cached timeline filmstrips, keyed by asset id + source span.
    pub(crate) filmstrips: HashMap<FilmstripKey, Filmstrip>,
    /// Source spans whose filmstrip extraction already failed.
    pub(crate) filmstrip_failed: std::collections::HashSet<FilmstripKey>,
    /// The filmstrip extractor, if one is running.
    filmstrip_job: Option<FilmstripJob>,
    /// Two-row timeline strips; off by default and only enabled while the
    /// preview can extract them (never in `--dump` or tests).
    pub(crate) filmstrip_enabled: bool,
    /// The monitor's EDL being built off-thread (proxy renders); `None` when
    /// idle.
    preview: Option<PreviewJob>,
    /// Off in tests and `--dump` (no worker, no monitor): only the real TUI
    /// pays for proxy renders.
    preview_enabled: bool,
    /// Progress for the status row while `preview` runs.
    pub preview_progress: Option<PreviewProgress>,
    /// The timeline range the current preview warms; playback crossing it
    /// starts a focused rebuild instead of rendering the whole sequence.
    pub(crate) preview_scope: Option<(f64, f64)>,
    /// Ranges already rendered by the EDL the monitor loaded; a seek inside
    /// one needs no still fallback.
    pub(crate) preview_ready: Vec<(f64, f64)>,
    /// Ranges the in-flight build has rendered so far; they replace
    /// `preview_ready` only when the build's EDL actually loads. Until the
    /// first Ready of a new build they still describe `last_preview`.
    pub(crate) preview_pending_ready: Vec<(f64, f64)>,
    /// A new build has started and has not delivered its first Ready yet, so
    /// that Ready must replace `preview_pending_ready`, not merge with the
    /// previous EDL's ranges.
    pub(crate) preview_pending_fresh: bool,
    /// A one-frame still rendering for an unproxied playhead.
    pub(crate) still: Option<StillJob>,
    /// The monitor is showing a still (until the window proxy or a stream).
    pub(crate) still_on_monitor: bool,
    /// The playhead position that still belongs to.
    pub(crate) still_at: Option<f64>,
    /// The playhead a still was last attempted for, so a failed render does
    /// not respawn ffmpeg every tick.
    pub(crate) still_tried: Option<f64>,
    /// Whether the current preview had any proxy render; a clean build clears
    /// the scope so playback never reloads the EDL for no reason.
    preview_needs_proxy: bool,
    /// Play starts a loopback MPEG-TS stream instead of waiting for a proxy.
    pub(crate) stream_enabled: bool,
    /// The live playback stream, if any. Dropping it cancels ffmpeg.
    pub(crate) stream: Option<crate::preview::StreamJob>,
    /// The stream's URL has been handed to mpv (the listener is up).
    pub(crate) stream_loaded: bool,
    /// mpv's stream position 0 maps to this timeline time.
    stream_offset: Option<f64>,
    /// Timeline target the cached EDL is loading at after a stream pause/seek.
    /// Until that load lands, mpv can briefly report the stream's 0 or the old
    /// file; neither may move the playhead.
    stream_handoff: Option<f64>,
    /// The last ready EDL, restored on pause/seek while streaming.
    pub(crate) last_preview: Option<crate::preview::PreviewBuild>,
    /// The status-bar crocodile's current reaction (or idle/blink).
    pub(crate) croc: CrocState,
    /// Session files as we last read/wrote them (see [`Seen`]).
    seen: Seen,
    /// A foreign change arrived while a mode held state; reload when back
    /// in Normal.
    reload_pending: bool,
    /// The server's durable job queue, as last polled by the jobs panel.
    pub(crate) jobs: Vec<JobRecord>,
    pub(crate) jobs_error: Option<String>,
    /// Throttles `job.list` while the panel is open.
    pub(crate) jobs_polled: Option<Instant>,
}

impl App {
    pub fn new(project: Project, path: PathBuf) -> Self {
        let history = History::default();
        Self::with_session(Session::from_history(project, history, path))
    }

    /// Adopt a session that may be file-backed or attached to `nile serve`.
    pub fn with_session(project: Session) -> Self {
        let mut app = Self {
            project,
            mode: Mode::Normal,
            playhead: 0.0,
            count: None,
            pending: Pending::None,
            reload_requested: false,
            quit: false,
            message: String::new(),
            #[cfg(test)]
            notice_writes: 0,
            command_from_pool: None,
            pool_on_monitor: false,
            pool_handoff: None,
            pending_pause: None,
            paused: true,
            loaded: false,
            dead: false,
            eof: false,
            mpv_error: None,
            exit_message: None,
            last_pool_sel: 0,
            last_pool_pos: 0.0,
            last_pool_asset: None,
            pool_marks: BTreeMap::new(),
            checks: BTreeMap::new(),
            last_import_dir: None,
            pending_import_picker: false,
            import_job: None,
            fx_scale_lock: true,
            active_track: 0,
            mouse_drag: None,
            timeline_view: TimelineView::default(),
            timeline_width: 80,
            job: None,
            waveforms: HashMap::new(),
            waveform_failed: std::collections::HashSet::new(),
            wave_job: None,
            keyframes: HashMap::new(),
            keyframe_job: None,
            thumbnails: HashMap::new(),
            thumb_job: None,
            filmstrips: HashMap::new(),
            filmstrip_failed: std::collections::HashSet::new(),
            filmstrip_job: None,
            filmstrip_enabled: false,
            preview: None,
            preview_enabled: false,
            preview_progress: None,
            preview_scope: None,
            preview_ready: Vec::new(),
            preview_pending_ready: Vec::new(),
            preview_pending_fresh: false,
            still: None,
            still_on_monitor: false,
            still_at: None,
            still_tried: None,
            preview_needs_proxy: false,
            stream_enabled: false,
            stream: None,
            stream_loaded: false,
            stream_offset: None,
            stream_handoff: None,
            last_preview: None,
            croc: CrocState::new(),
            seen: Seen::default(),
            reload_pending: false,
            jobs: Vec::new(),
            jobs_error: None,
            jobs_polled: None,
        };
        // The disk state we start from: anything later is foreign.
        app.note_seen();
        app
    }

    /// The active track index, clamped to a valid one.
    pub fn active(&self) -> usize {
        self.active_track
            .min(self.project.timeline.tracks.len().saturating_sub(1))
    }

    /// The active track, if any.
    pub fn track(&self) -> Option<&Track> {
        self.project.timeline.track(self.active())
    }

    pub fn set_message(&mut self, msg: &str) {
        #[cfg(test)]
        {
            self.notice_writes += 1;
        }
        crate::log::line(msg);
        self.message = msg.to_string();
    }

    /// Append a suffix to the current notice through the single message
    /// writer, so logging and test notice counts still see one write.
    pub fn append_message(&mut self, suffix: &str) {
        let msg = format!("{}{}", self.message, suffix);
        self.set_message(&msg);
    }

    /// An error — a refused edit, a bad form value, or an infrastructure
    /// failure (preview/reload/save/worker): the croc hisses.
    pub(crate) fn fail(&mut self, msg: &str) {
        self.croc.play(CrocAct::Hiss);
        self.set_message(msg);
    }

    /// Remember the on-disk times of the session files — after a load, or
    /// after a save we made (so our own writes don't read as foreign).
    fn note_seen(&mut self) {
        self.seen = Seen {
            project: stamp(self.project.path()),
            history: stamp(&Histories::sidecar_path(self.project.path())),
            legacy_history: stamp(&nle_store::state::legacy_history_path(self.project.path())),
            register: stamp(&nle_store::register_path(self.project.path())),
            legacy_register: stamp(&nle_store::state::legacy_clipboard_path(
                self.project.path(),
            )),
        };
    }

    fn note_project(&mut self) {
        self.seen.project = stamp(self.project.path());
    }

    fn note_history(&mut self) {
        self.seen.history = stamp(&Histories::sidecar_path(self.project.path()));
        self.seen.legacy_history =
            stamp(&nle_store::state::legacy_history_path(self.project.path()));
    }

    /// After a failed save rolled the disk back, re-baseline the Seen stamps
    /// only if Session still agrees the disk is ours; a real foreign write
    /// stays visible to `watch_foreign`.
    fn note_if_current(&mut self) {
        if !self.project.changed_on_disk() {
            self.note_project();
            self.note_history();
        }
    }

    /// Capture the cursor/view fields a command may move before saving, so a
    /// failed save can restore them with the rolled-back project.
    pub(crate) fn snapshot_ui(&self) -> UiSnapshot {
        UiSnapshot {
            active_track: self.active_track,
            playhead: self.playhead,
            timeline_view: self.timeline_view,
        }
    }

    /// Restore a [`UiSnapshot`] after a failed save.
    pub(crate) fn restore_ui(&mut self, snapshot: UiSnapshot) {
        self.active_track = snapshot.active_track;
        self.playhead = snapshot.playhead;
        self.timeline_view = snapshot.timeline_view;
    }

    fn note_register(&mut self) {
        self.seen.register = stamp(&nle_store::register_path(self.project.path()));
        self.seen.legacy_register = stamp(&nle_store::state::legacy_clipboard_path(
            self.project.path(),
        ));
    }

    /// The project file's name as the refusal notice shows it. A project is
    /// not necessarily `nile.json` (`--project trip.json`, a renamed file).
    fn project_name(&self) -> &str {
        self.project
            .path()
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("the project file")
    }

    /// Whether the project or its undo sidecar moved under us. The register
    /// is a separate file and must not block a project write.
    fn project_changed(&self) -> bool {
        !self.project.is_remote()
            && (stamp(self.project.path()) != self.seen.project
                || stamp(&Histories::sidecar_path(self.project.path())) != self.seen.history
                || stamp(&nle_store::state::legacy_history_path(self.project.path()))
                    != self.seen.legacy_history)
    }

    /// Whether a shell wrote the yank register under us. Kept separate from
    /// [`Self::project_changed`] so a `nile yank` blocks only the register
    /// write, not an unrelated timeline save.
    fn register_changed(&self) -> bool {
        !self.project.is_remote()
            && (stamp(&nle_store::register_path(self.project.path())) != self.seen.register
                || stamp(&nle_store::state::legacy_clipboard_path(
                    self.project.path(),
                )) != self.seen.legacy_register)
    }

    /// The shared session file a shell wrote since we last read or wrote it,
    /// named as the sidecar on disk. `None` = in sync. The name is what the
    /// refusal notice shows, so it must match the file that actually changed.
    fn foreign_file(&self) -> Option<String> {
        if self.project.is_remote() {
            return None;
        }
        if stamp(self.project.path()) != self.seen.project {
            return Some(self.project_name().to_string());
        }
        if stamp(&Histories::sidecar_path(self.project.path())) != self.seen.history {
            return Some("history.json".to_string());
        }
        let legacy_history = nle_store::state::legacy_history_path(self.project.path());
        if stamp(&legacy_history) != self.seen.legacy_history {
            return Some(sidecar_name(&legacy_history, "history.json"));
        }
        if stamp(&nle_store::register_path(self.project.path())) != self.seen.register {
            return Some("clipboard.json".to_string());
        }
        let legacy_register = nle_store::state::legacy_clipboard_path(self.project.path());
        if stamp(&legacy_register) != self.seen.legacy_register {
            return Some(sidecar_name(&legacy_register, "clipboard.json"));
        }
        None
    }

    /// Whether a shell wrote one of the shared files since we last read or
    /// wrote it.
    fn external_change(&self) -> bool {
        self.foreign_file().is_some()
    }

    /// Whether Play should stream: only when the timeline actually needs a
    /// proxy render and a ready EDL exists to fall back to on seek/pause.
    pub(crate) fn needs_stream(&self) -> bool {
        self.stream_enabled
            && self.preview_needs_proxy
            && self.last_preview.is_some()
            && self.stream.is_none()
            && !self.playhead_is_ready()
    }

    /// Is the playhead inside a window this build already rendered? The
    /// cached EDL plays those frame-exactly (each proxy is a whole clip, so a
    /// cut and a scale change land on the same frame as the export), and the
    /// continuous audio master removes the seam. A playhead in an unrendered
    /// window would be black, so only then does Play need the stream.
    fn playhead_is_ready(&self) -> bool {
        self.preview_ready
            .iter()
            .any(|(start, end)| self.playhead >= *start && self.playhead < *end)
    }

    pub(crate) fn streaming(&self) -> bool {
        self.stream.is_some()
    }

    /// Start a loopback MPEG-TS stream at the playhead. mpv sees stream time
    /// 0; `sync` adds `stream_offset` back to timeline coordinates.
    pub(crate) fn start_stream(&mut self) {
        if self.stream.is_some() {
            return;
        }
        let at = nle_core::Seconds::new((self.playhead * 1e6).round() as i64, 1_000_000);
        match crate::preview::stream::start(&self.project, at) {
            Ok(job) => {
                let start = secs_f64(&job.start);
                self.stream = Some(job);
                self.stream_offset = Some(start);
                self.stream_handoff = None;
                if start != self.playhead {
                    // A transition was snapped to its start.
                    self.playhead = start;
                }
                // Do not block Play waiting for ffmpeg: `poll_stream` hands the
                // URL to mpv once the loopback listener is actually up.
                self.stream_loaded = false;
                self.set_message("starting preview…");
            }
            Err(e) => self.fail(&format!("preview stream: {e}")),
        }
    }

    /// Cancel the stream and restore the cached EDL at `target`. `resume`
    /// keeps a seek during playback playing; a pause passes false.
    pub(crate) fn stop_stream(&mut self, player: &dyn Mpv, target: f64, resume: bool) {
        if self.stream.take().is_none() {
            return;
        }
        self.stream_offset = None;
        self.stream_loaded = false;
        self.still_on_monitor = false;
        self.still_at = None;
        if let Some(build) = &self.last_preview {
            self.stream_handoff = Some(target);
            // The EDL being loaded may be a build whose Ready ranges landed
            // while the stream owned the monitor; its readiness replaces the
            // previous EDL's.
            self.preview_ready = self.preview_pending_ready.clone();
            player.load_with_audio(&build.url, Some(target), build.audio.as_deref());
            player.set_pause(!resume);
        }
    }

    pub fn sync(&mut self, st: &PlaybackState) {
        let before = self.playhead;
        // Authority split: while PLAYING, mpv's streamed position drives
        // the playhead (only it knows the live position). While PAUSED,
        // the MODEL owns it — the playhead only moves through our own
        // seeks and frame-steps, so mpv's drift-flavored reports (EDL
        // boundaries sit off the project grid) can never fight the
        // canonical positions that cuts, the white indicator, and edit
        // keys depend on.
        //
        // The pool left the monitor, but mpv may still report the pooled file
        // until `loadfile` swaps in the timeline EDL. Wait until the new file
        // reports the landing position before letting its clock drive the
        // playhead — otherwise the pool's end can be snapped onto a cut.
        let mut landed = false;
        if self.pool_on_monitor
            && let Some(landing) = self.pool_handoff
            && st.file_loaded
        {
            let tol = self.project.fps.as_ref().map_or(0.05, |f| 2.0 / secs(f));
            if st.time_pos.is_some_and(|t| (t - landing).abs() <= tol) {
                self.pool_handoff = None;
                self.pool_on_monitor = false;
                // The model already owns the landing; don't snap it here.
                self.playhead = landing.clamp(0.0, self.last_frame());
                landed = true;
            }
        }
        // A stream pause/seek swapped in the cached EDL. Ignore mpv's clock
        // until that file lands near the target (or is paused): the stream's
        // last report and the EDL's initial 0 would otherwise yank the
        // playhead backward on pause.
        if let Some(target) = self.stream_handoff
            && st.file_loaded
        {
            let tol = self.project.fps.as_ref().map_or(0.05, |f| 2.0 / secs(f));
            if st.paused || st.time_pos.is_some_and(|t| (t - target).abs() <= tol) {
                self.stream_handoff = None;
                self.playhead = target.clamp(0.0, self.last_frame());
                landed = true;
            }
        }
        // In extend mode mpv plays the material preview, whose position 0 is
        // the range start: translate back to timeline coordinates.
        if !st.paused
            && st.file_loaded
            && !landed
            && self.stream_handoff.is_none()
            && let Some(t) = st.time_pos
        {
            if is_pool(self) {
                // The monitor is a raw pooled file: position is asset
                // seconds, no EDL translation. After the EOF hand-back the
                // mode is still Pool but the monitor is the timeline EDL.
                if self.pool_on_monitor {
                    set_pool_pos(self, t);
                }
            } else if !self.pool_on_monitor {
                // `pool_on_monitor` covers the hand-off window: mode is
                // already Normal, but the asynchronous EDL reload has not
                // landed yet and mpv is still reporting the pooled file.
                let t = match &self.mode {
                    Mode::Extend(st) => preview_timeline_at(&st.preview_off, &st.preview_speed, t),
                    // Until `poll_stream` has loaded the URL, mpv is still
                    // reporting the cached EDL's absolute clock: adding the
                    // stream offset there would double it.
                    _ if self.stream_loaded => t + self.stream_offset.unwrap_or(0.0),
                    _ => t,
                };
                let snapped = snap_to_frame(t, self.project.fps.as_ref());
                self.playhead = match &self.mode {
                    // Extend mode: stay within the armed range — the
                    // material preview can't drive the playhead past the
                    // segment's end (or before its start).
                    Mode::Extend(st) => clamp_extend(st, snapped),
                    _ => snap_to_cut(snapped, &self.project, self.active())
                        .clamp(0.0, self.last_frame()),
                };
            }
        }
        self.paused = st.paused;
        self.loaded = st.file_loaded;
        self.dead = st.dead;
        // A one-frame still is always "at EOF"; that must not read as the
        // sequence's end (Space would restart at 0 instead of playing on).
        // EOF only counts for a loaded file, not a stale flag across a load.
        self.eof = st.eof && st.file_loaded && !self.still_on_monitor;
        // Pool at EOF: pin the asset clock to its last frame so the strip
        // marker and the status don't read a couple frames short of the
        // probe duration. The timeline cursor is untouched (and restored on
        // close).
        if is_pool(self) && st.eof {
            let sel = pool_sel(self).unwrap_or(0);
            if let Some(d) = self.project.media.get(sel).and_then(|a| a.duration()) {
                let last = pool_last_frame(self, secs(&d));
                set_pool_pos(self, last);
            }
        }
        if let Some(e) = &st.last_error {
            if self.mpv_error.as_deref() != Some(e.as_str()) {
                crate::log::line(&format!("mpv: {e}"));
            }
            self.mpv_error = Some(e.clone());
        }
        if (self.playhead - before).abs() > 1e-9 {
            self.follow_timeline();
        }
    }

    pub fn total(&self) -> f64 {
        // Timeline::end includes the sequence tail — deletes/trims of the
        // last clip leave a trailing gap that the UI must keep showing.
        secs(&self.project.timeline.end())
    }

    /// The span the rows and the viewport draw. In extend mode the playhead
    /// can roam past the last cut (handle material), so the row rescales to
    /// keep the projected range visible; the viewport must use the same span
    /// or the extension is clipped away.
    pub(crate) fn view_total(&self) -> f64 {
        let base = self.total().max(0.001);
        if matches!(self.mode, Mode::Extend(_)) {
            base.max(self.playhead)
        } else {
            base
        }
    }

    /// The current horizontal viewport for a given bar width.
    pub(crate) fn timeline_viewport(&self, width: u16) -> Viewport {
        self.timeline_view
            .viewport(self.view_total(), width, self.project.fps.as_ref())
    }

    /// Source in/out marks for the selected pooled asset.
    pub(crate) fn source_marks(&self) -> PoolMarks {
        let Some(sel) = pool_sel(self) else {
            return PoolMarks::default();
        };
        let Some(id) = self.project.media.get(sel).map(|a| a.id) else {
            return PoolMarks::default();
        };
        self.pool_marks.get(&id).copied().unwrap_or_default()
    }

    /// Where the external import picker should start: the last folder this
    /// session, else the selected asset's folder, else the project's.
    pub(crate) fn import_start_dir(&self) -> PathBuf {
        self.last_import_dir
            .clone()
            .filter(|p| p.is_dir())
            .or_else(|| {
                pool_sel(self)
                    .and_then(|i| self.project.media.get(i))
                    .and_then(|a| a.path.parent().map(|p| p.to_path_buf()))
                    .filter(|p| p.is_dir())
            })
            .or_else(|| {
                self.project
                    .path()
                    .parent()
                    .map(|p| p.to_path_buf())
                    .filter(|p| p.is_dir())
            })
            .unwrap_or_else(|| PathBuf::from("."))
    }

    /// Record the terminal width and derive the timeline bar's usable width.
    pub(crate) fn note_terminal_width(&mut self, terminal_width: u16) {
        let label = if self.project.timeline.tracks.len() > 1 {
            panels::timeline::TRACK_GUTTER_W
        } else {
            0
        };
        self.timeline_width = terminal_width.saturating_sub(2 + label);
    }

    pub(crate) fn zoom_timeline(&mut self, factor: f64) {
        let max_zoom = self.max_zoom_now();
        let before = self.timeline_view;
        self.timeline_view.zoom_by(
            factor,
            self.playhead,
            self.total().max(1e-9),
            self.timeline_width,
            self.project.fps.as_ref(),
        );
        if max_zoom <= 1.0 + 1e-9 {
            if factor < 1.0 {
                self.set_message("timeline fit");
            } else {
                self.set_message(
                    "fit is already one frame per column — the project is shorter than the view",
                );
            }
        } else if self.timeline_view == before {
            if factor > 1.0 {
                self.set_message("already at the closest zoom (one frame per column)");
            } else {
                self.set_message("timeline fit");
            }
        } else {
            self.set_message(&format!("zoom {:.2}×", self.timeline_view.zoom));
        }
        self.save_session_state();
    }

    pub(crate) fn toggle_timeline_zoom(&mut self) {
        let max_zoom = self.max_zoom_now();
        self.timeline_view.toggle(
            self.playhead,
            self.total().max(1e-9),
            self.timeline_width,
            self.project.fps.as_ref(),
        );
        if max_zoom <= 1.0 + 1e-9 {
            self.set_message(
                "fit is already one frame per column — the project is shorter than the view",
            );
        } else if self.timeline_view.zoom <= 1.0 + 1e-9 {
            self.set_message("timeline fit");
        } else {
            self.set_message(&format!("zoom {:.2}×", self.timeline_view.zoom));
        }
        self.save_session_state();
    }

    /// Toggle the two-row timeline strips, starting their worker when they
    /// come back on. The same wording is used by the key and `:filmstrip`.
    ///
    /// Strips are extracted from the live preview; with no monitor (`--dump`)
    /// there is nothing to fill them, so turning them on is refused rather
    /// than announced.
    pub(crate) fn set_filmstrips(&mut self, on: bool) {
        if !on {
            self.filmstrip_enabled = false;
            self.set_message("filmstrips off");
        } else if self.preview_enabled {
            self.filmstrip_enabled = true;
            start_filmstrips(self);
            self.set_message("filmstrips on");
        } else {
            self.filmstrip_enabled = false;
            self.set_message("filmstrips need the live preview — not available in --dump");
        }
    }

    pub(crate) fn toggle_filmstrips(&mut self) {
        self.set_filmstrips(!self.filmstrip_enabled);
    }

    pub(crate) fn pan_timeline(&mut self, fraction: f64) {
        self.timeline_view.pan_by(
            fraction,
            self.total().max(1e-9),
            self.timeline_width,
            self.project.fps.as_ref(),
        );
        self.save_session_state();
    }

    /// Persist the viewport and active track beside the project. Failure is
    /// logged only: UI state is convenience and must not replace the message.
    pub(crate) fn save_session_state(&self) {
        // An untouched fresh session has no project file yet: leave no view
        // sidecar behind for a project that does not exist.
        if !self.project.is_remote() && !self.project.path().exists() {
            return;
        }
        let state = view_state::SessionState {
            view: self.timeline_view,
            active_track: self.active_track,
            pool_marks: self.pool_marks.clone(),
        };
        if let Err(e) = view_state::save(self.project.path(), state) {
            crate::log::line(&format!("session state save failed: {e}"));
        }
    }

    fn max_zoom_now(&self) -> f64 {
        TimelineView::max_zoom(
            self.view_total(),
            self.timeline_width,
            self.project.fps.as_ref(),
        )
    }

    /// Keep the playhead in the zoomed viewport after a seek, edit or playback
    /// tick. Fitting the whole timeline is a no-op.
    pub(crate) fn follow_timeline(&mut self) {
        self.timeline_view.follow(
            self.playhead,
            self.view_total(),
            self.timeline_width,
            self.project.fps.as_ref(),
        );
    }

    /// The last representable playhead position — a timeline of `dur` spans
    /// `[0, dur)`, so `dur` itself is past the final frame.
    fn last_frame(&self) -> f64 {
        secs(&self.project.last_frame())
    }

    fn guard_loaded(&mut self) -> bool {
        if self.loaded {
            true
        } else {
            self.set_message("monitor is still loading…");
            false
        }
    }

    fn seek_rel(&mut self, player: &dyn Mpv, delta: f64) {
        if self.guard_loaded() {
            if self.stream.is_some() {
                let target = (self.playhead + delta).clamp(0.0, self.last_frame());
                self.seek_to(player, target);
                return;
            }
            player.seek_relative(delta);
            // Model-authoritative while paused: h/l moves the playhead by
            // the same arithmetic the display uses.
            self.playhead = (self.playhead + delta).clamp(0.0, self.last_frame());
            self.note_handoff_seek(self.playhead);
            self.follow_timeline();
        }
    }

    fn seek_to(&mut self, player: &dyn Mpv, t: f64) {
        if self.guard_loaded() {
            // A timeline of `dur` spans `[0, dur)`: clamp onto its last frame,
            // not the end boundary.
            let target = t.clamp(0.0, self.last_frame());
            // A live stream is forward-only: a seek returns to the cached EDL
            // first, then moves the playhead. Pause if it was paused.
            if self.stream.is_some() {
                let resume = !self.paused;
                self.stop_stream(player, target, resume);
            }
            // Model position is authoritative when paused: set it now.
            self.playhead = target;
            self.note_handoff_seek(target);
            self.follow_timeline();
            // Nudge a few ms INTO the target instant: EDL segment
            // boundaries sit a hair after the cut (source frame rounding),
            // so an exact seek would display the PREVIOUS segment's last
            // frame (gap/black) — the clip's color only appears after one
            // manual frame-step. 4ms clears the drift seen on this
            // machine's timelines.
            player.seek_absolute(target + 0.004);
        }
    }

    /// A seek during a monitor hand-off is the *new* landing: mpv applies it
    /// to the file being loaded, so its first report is this position and the
    /// wait ends there. Leaving the old landing would make `sync` wait for a
    /// position the user already left — and snap the playhead back to it if a
    /// report happened to pass. Both absolute and relative seeks call this.
    fn note_handoff_seek(&mut self, target: f64) {
        if self.pool_on_monitor && !is_pool(self) {
            self.pool_handoff = Some(target);
        }
    }

    /// Move the playhead by `n` frames, model-authoritative and clamped to
    /// the sequence. A vim count can be huge (saturated u32); one arithmetic
    /// move avoids a per-frame loop. f/F seek the monitor here afterward.
    fn step_playhead_by(&mut self, dir: i64, n: u32) {
        let Some(fps) = self.project.fps.as_ref() else {
            return;
        };
        let f = secs(fps);
        // One quantizer: the last frame is `dur - 1/fps`, not
        // `ceil(dur * fps) - 1` — an off-grid end (an unsnapped import) would
        // otherwise let `f`/`F` step past `last_frame`.
        let last = frame_of(Some(fps), self.last_frame());
        let idx = ((self.playhead * f).round() as i64)
            .saturating_add(dir.saturating_mul(n as i64))
            .clamp(0, last);
        self.playhead = idx as f64 / f;
        self.follow_timeline();
    }
}

mod keys;

#[cfg(test)]
pub(crate) use keys::command::COMMAND_HELP;

use keys::extend::{clamp_extend, preview_timeline_at};
use keys::pool::{load_pool_preview_at, pool_last_frame, pool_strip_active};

// ------------------------------------------------------------ keys

/// Yazi is absent: open the `:import` line instead. The pool's selection has
/// to be remembered first, because Command mode replaces Pool mode.
fn open_import_fallback(app: &mut App) {
    if is_pool(app) {
        remember_pool(app);
        if let Mode::Pool(p) = app.mode {
            app.command_from_pool = Some(p);
        }
    }
    app.mode = Mode::Command("import ".to_string());
    app.set_message("yazi not found — Tab completes paths");
}

// ------------------------------------------------------------ extend mode

mod actions;

pub(crate) use actions::clip_under;

// ------------------------------------------------------------ edit plumbing

// ------------------------------------------------------------ extend mode

// ------------------------------------------------------------ rendering

/// How long a preview build runs before the status row announces it. A warm
/// cache (or a no-proxy timeline) finishes in milliseconds; without this every
/// edit flashed `building preview…` for a frame.
const PREVIEW_NOTICE_DELAY: Duration = Duration::from_millis(200);

#[cfg(test)]
mod tests;
