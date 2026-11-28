//! The terminal dashboard: timeline visualization, vim keys, live playhead.
//!
//! Input model: a small vim. Counts work (`3l` = seek 3s), `gg`/`G` jump to
//! ends, `j`/`k` walk cut points, `w`/`b` walk clip starts, `:` opens a
//! command line. Playback keys are sent to mpv; state flows back through
//! the reader thread and is rendered on the next tick (~20fps redraw).

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use anyhow::Context;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use serde::{Deserialize, Serialize};

use nle_core::action;
use nle_core::expect::CheckResult;
use nle_core::jobs::JobRecord;
use nle_core::timeline::{Segment as TimelineSegment, Track, TransitionKind};
use nle_core::{
    Armed, Clip, Histories, History, Project, frame_of, load_register_without_migration,
    track_label,
};

use crate::session::Session;

use crate::filmstrip::{Filmstrip, FilmstripKey};
use crate::mpv::{Mpv, PlaybackState};
use crate::thumbnails::Thumbnail;
use crate::waveform::Waveform;

mod motion;
mod panels;
mod view_state;

use panels::render;

use motion::{TimelineView, Viewport, fmt_timecode, gap_under, secs, snap_to_cut, snap_to_frame};

// ------------------------------------------------------------ cut motions

mod croc;
mod import_picker;
mod jobs;

use croc::{CrocAct, CrocState};
use jobs::{
    FilmstripJob, ImportJob, Job, KeyframeJob, PreviewJob, PreviewProgress, ThumbnailJob, WaveJob,
    poll_filmstrips, poll_import, poll_job, poll_jobs, poll_keyframes, poll_preview,
    poll_thumbnails, poll_waveforms, start_filmstrips, start_import, start_preview,
};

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
}

/// Job-queue panel state: the selected row. "Panel open" and the cursor
/// travel together, like the other panels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JobsState {
    pub sel: usize,
}

/// Visual segment selection on one track. `anchor` and `cursor` are segment
/// indices; the selected set is the inclusive range between them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VisualState {
    pub track: usize,
    pub anchor: usize,
    pub cursor: usize,
}

/// Extend-mode session state. All bounds are timeline seconds; `hi` is
/// `None` for unbounded ranges (gap extension past the end). `mat` is
/// the asset-material span for display (clip-armed only — gaps have no
/// material). `preview_off` translates seeks: `mpv = playhead - off`.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtendState {
    /// The track the armed boundary lives on.
    pub track: usize,
    pub armed: Armed,
    pub edge_pos: f64,
    pub ripple: bool,
    pub lo: f64,
    pub hi: Option<f64>,
    pub mat: Option<(f64, f64)>,
    pub preview_off: f64,
}

/// Media-pool panel state: the selected row, the preview clock (asset
/// seconds), and the timeline playhead to restore on close. A `Mode` variant
/// so "pool is open" and its selection can't drift apart.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PoolState {
    pub sel: usize,
    pub pos: f64,
    pub resume: f64,
}

/// Source in/out marks for one pooled asset. Session state; marks are keyed
/// by asset id so switching rows never applies one file's range to another.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct PoolMarks {
    pub in_at: Option<f64>,
    pub out_at: Option<f64>,
}

/// One expectation's verdict from the last `:annotation check`: what the
/// render said, and the timeline second its anchor starts at (the marker
/// row's placement comes from the report, not from a second evaluation).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CheckMark {
    pub result: CheckResult,
    pub start: f64,
}

/// A one-field transition length form, opened by `x`/`X` when the playhead
/// is inside a blend. `frames` is the typed text (blank = keep `current`).
#[derive(Debug, Clone, PartialEq)]
pub struct TransitionForm {
    pub id: u32,
    /// The blend's start (the action targets it).
    pub start: f64,
    pub kind: TransitionKind,
    pub frames: String,
    pub current: i64,
}

/// Effects-panel state: the clip whose effects are listed, the row under the
/// cursor, and the open "add effect" form (if any). A `Mode` variant so
/// "panel is open" and its target can't drift apart.
#[derive(Debug, Clone, PartialEq)]
pub struct FxState {
    pub clip: u32,
    pub sel: usize,
    pub form: Option<FxForm>,
}

/// A structured "add/edit effect" form: one string per parameter. The values
/// are typed into pre-labelled fields (no shell-style flags in the TUI), then
/// handed to `effect_from_args` — the same parser the CLI uses — so the
/// required fields and neutral defaults can't drift.
#[derive(Debug, Clone, PartialEq)]
pub struct FxForm {
    pub kind: &'static str,
    pub fields: Vec<FxField>,
    pub focus: usize,
    /// `Some(index)` when the form edits an existing effect in place;
    /// `None` appends a new one.
    pub editing: Option<usize>,
    /// Scale only: keep the width/height ratio while typing (`a` toggles).
    pub lock: bool,
    /// The ratio to preserve when `lock` is on (`width / height`).
    pub aspect: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FxField {
    pub label: &'static str,
    pub value: String,
    /// The applied value while editing: shown beside the blank input and used
    /// when the input is left blank.
    pub previous: Option<String>,
    pub kind: FieldKind,
    /// The letter that focuses this field. `None` for text fields, which must
    /// accept every letter as input.
    pub key: Option<char>,
}

impl FxField {
    /// The string to parse: what was typed, or the previous value while
    /// editing with the input still blank.
    fn effective(&self) -> &str {
        let typed = self.value.trim();
        if typed.is_empty() {
            self.previous.as_deref().unwrap_or("")
        } else {
            typed
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FieldKind {
    /// Decimal (percentages, eq values; `-` is allowed).
    Float,
    /// A file path (any printable character).
    Path,
    /// An on/off option: space (or its jump key) toggles it.
    Toggle,
}

/// Which two-key sequence is waiting for its second keystroke (`gg`, `dd`, `yy`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Pending {
    None,
    G,
    D,
    Y,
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

/// The files a session shares with the shell — `nile.json`, its undo
/// sidecar, and the yank register — and how we last saw them. A foreign
/// stamp means a shell command got there first.
#[derive(Debug, Default)]
struct Seen {
    project: Option<Stamp>,
    history: Option<Stamp>,
    register: Option<Stamp>,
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
    /// An edit landed while a preview rendered: build again when it ends.
    preview_dirty: bool,
    /// Off in tests and `--dump` (no worker, no monitor): only the real TUI
    /// pays for proxy renders.
    preview_enabled: bool,
    /// Progress for the status row while `preview` runs.
    pub preview_progress: Option<PreviewProgress>,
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
            preview_dirty: false,
            preview_enabled: false,
            preview_progress: None,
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
        crate::log::line(msg);
        self.message = msg.to_string();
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
            register: stamp(&action::register_path(self.project.path())),
        };
    }

    fn note_project(&mut self) {
        self.seen.project = stamp(self.project.path());
    }

    fn note_history(&mut self) {
        self.seen.history = stamp(&Histories::sidecar_path(self.project.path()));
    }

    fn note_register(&mut self) {
        self.seen.register = stamp(&action::register_path(self.project.path()));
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
                || stamp(&Histories::sidecar_path(self.project.path())) != self.seen.history)
    }

    /// Whether a shell wrote the yank register under us. Kept separate from
    /// [`Self::project_changed`] so a `nile yank` blocks only the register
    /// write, not an unrelated timeline save.
    fn register_changed(&self) -> bool {
        !self.project.is_remote()
            && stamp(&action::register_path(self.project.path())) != self.seen.register
    }

    /// The shared session file a shell wrote since we last read or wrote it,
    /// named as the sidecar on disk. `None` = in sync. The name is what the
    /// refusal notice shows, so it must match the file that actually changed.
    fn foreign_file(&self) -> Option<&str> {
        if self.project.is_remote() {
            return None;
        }
        if stamp(self.project.path()) != self.seen.project {
            return Some(self.project_name());
        }
        if stamp(&Histories::sidecar_path(self.project.path())) != self.seen.history {
            return Some("history.json");
        }
        if self.register_changed() {
            return Some("clipboard.json");
        }
        None
    }

    /// Whether a shell wrote one of the shared files since we last read or
    /// wrote it.
    fn external_change(&self) -> bool {
        self.foreign_file().is_some()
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
        // In extend mode mpv plays the material preview, whose position 0 is
        // the range start: translate back to timeline coordinates.
        if !st.paused
            && st.file_loaded
            && !landed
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
                    Mode::Extend(st) => t + st.preview_off,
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
        self.eof = st.eof;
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
            4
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

// ------------------------------------------------------------ event loop

/// How long the transport must be still before the session playhead is
/// written to the project. Long enough that holding `l` or playing back
/// doesn't write a project file per frame; short enough that a shell sees
/// where the cursor is shortly after it stops moving.
const PLAYHEAD_FLUSH_IDLE: Duration = Duration::from_millis(1000);

/// A monitor that does nothing: the `--dump` path renders state, it never
/// plays, so the handlers get a no-op player.
struct NullMpv;

impl Mpv for NullMpv {
    fn state(&self) -> PlaybackState {
        PlaybackState {
            time_pos: None,
            duration: None,
            paused: true,
            file_loaded: false,
            eof: false,
            dead: false,
            last_error: None,
        }
    }
    fn load(&self, _url: &str, _start: Option<f64>) {}
    fn set_pause(&self, _on: bool) {}
    fn toggle_pause(&self) {}
    fn seek_absolute(&self, _target: f64) {}
    fn seek_relative(&self, _delta: f64) {}
    fn set_media_title(&self, _title: &str) {}
}

/// Apply a restored session, clamping the track to the project's track list.
fn apply_session_state(app: &mut App, state: view_state::SessionState) {
    app.timeline_view = state.view;
    app.active_track = state
        .active_track
        .min(app.project.timeline.tracks.len().saturating_sub(1));
    app.pool_marks = state
        .pool_marks
        .into_iter()
        .filter(|(id, _)| app.project.asset(*id).is_some())
        .collect();
}

/// Render the TUI once at `size` and return a text dump: the project path and
/// model state (as `nile show` prints it), then the grid with a column ruler.
/// A scratch directory that removes itself on every exit path, including
/// the error paths of the dump.
struct ScratchDir(PathBuf);

impl ScratchDir {
    fn create(root: &std::path::Path, nanos: u128) -> anyhow::Result<Self> {
        let dir = root.join(format!("nle-dump-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("creating the dump scratch dir at {}", dir.display()))?;
        Ok(Self(dir))
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Feed `keys` first (`\n` = Enter, `\e` = Esc) to reach a state.
///
/// The keys run through the real handlers, which save the project, the undo
/// sidecar, and the register — so the dump runs on a temp **copy** of all
/// three: a diagnostic must never touch what it is diagnosing (a dump with an
/// editing key used to rewrite the project you were looking at).
pub fn dump(
    project: Project,
    path: PathBuf,
    size: (u16, u16),
    keys: &str,
) -> anyhow::Result<String> {
    dump_with_dir(project, path, size, keys, std::env::temp_dir())
}

/// `dump` with the scratch root injected, so an unwritable environment can be
/// tested without mutating process-global `TMPDIR`.
fn dump_with_dir(
    project: Project,
    path: PathBuf,
    size: (u16, u16),
    keys: &str,
    scratch_root: PathBuf,
) -> anyhow::Result<String> {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    // A private scratch dir: the keys run through the real handlers, which
    // save, so everything must land somewhere disposable.
    let nanos = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = ScratchDir::create(&scratch_root, nanos)?;
    let copy = dir.path().join(
        path.file_name()
            .unwrap_or_else(|| std::ffi::OsStr::new("dump.json")),
    );
    project
        .save(&copy)
        .with_context(|| format!("saving the dump copy at {}", copy.display()))?;
    let mut app = App::new(project, copy);
    // Bring the session state along (undo depth, the register) so the dump
    // shows the same thing. Read the source sidecars directly — not
    // `Histories::load_project`, whose legacy migration would write — and let
    // every save land in the scratch copy's state dir.
    app.project
        .set_histories(Histories::load(&Histories::sidecar_path(&path)).unwrap_or_default());
    app.project
        .set_register(load_register_without_migration(&path));
    apply_session_state(&mut app, view_state::load(&path));
    // The handlers guard on this (mpv "loaded"); the dump has no monitor.
    app.loaded = true;
    app.note_terminal_width(size.0);
    let player = NullMpv;
    for k in keys.chars() {
        let code = match k {
            '\n' => KeyCode::Enter,
            '\t' => KeyCode::Tab,
            '\x1b' => KeyCode::Esc,
            c => KeyCode::Char(c),
        };
        handle_key(&mut app, &player, KeyEvent::new(code, KeyModifiers::NONE));
    }
    let (w, h) = size;
    let mut term = Terminal::new(TestBackend::new(w, h)).context("creating the dump terminal")?;
    term.draw(|f| render(f, &app))
        .context("rendering the dump")?;
    let buf = term.backend().buffer();

    let mut out = format!("project: {}\n", path.display());
    out.push_str(&crate::cmd::project::show_report(&app.project));
    out.push_str(&format!(
        "\nmode: {:?} · active: {} · playhead: {} s (f{}) · paused: {} · eof: {} · pool-on-monitor: {} · pool-handoff: {:?}\nmessage: {:?}\n",
        app.mode,
        track_label(&app.project, app.active()),
        app.playhead,
        frame_of(app.project.fps.as_ref(), app.playhead),
        app.paused,
        app.eof,
        app.pool_on_monitor,
        app.pool_handoff,
        app.message,
    ));
    out.push_str(&format!("=== grid {w}x{h} ===\n"));
    let ruler = |step: u16| -> String {
        let mut s = String::from("    ");
        for x in 0..w {
            s.push(if x % step == 0 { '|' } else { ' ' });
        }
        s
    };
    out.push_str(&ruler(10));
    out.push('\n');
    out.push_str("    ");
    for x in 0..w {
        out.push(char::from_digit((x / 10 % 10) as u32, 10).unwrap_or(' '));
    }
    out.push('\n');
    out.push_str("    ");
    for x in 0..w {
        out.push(char::from_digit((x % 10) as u32, 10).unwrap_or(' '));
    }
    out.push('\n');
    for y in 0..h {
        let row: String = (0..w)
            .map(|x| buf[(x, y)].symbol().chars().next().unwrap_or(' '))
            .collect();
        out.push_str(&format!("{y:>3} {row}\n"));
    }
    Ok(out)
}

/// The live TUI's non-session defaults. Filmstrips stay off until the user
/// asks for them; keeping this in one testable place stops `run` from quietly
/// re-enabling the extractor.
fn enable_live_monitor(app: &mut App) {
    app.preview_enabled = true;
}

pub fn run<P: Mpv>(session: Session, player: P) -> anyhow::Result<()> {
    let mut terminal = ratatui::init(); // raw mode + alternate screen + panic hook
    let mut app = App::with_session(session);
    // Open where `nile seek` (or the last session) left the playhead.
    app.playhead = secs(&app.project.playhead);
    // Restore the session viewport and active track after the playhead: don't
    // let a load-time follow discard a saved pan.
    let session = view_state::load(app.project.path());
    apply_session_state(&mut app, session);
    // Build the monitor off-thread before the first frame: a cold proxy can
    // take seconds and the status row will show it.
    enable_live_monitor(&mut app);
    start_preview(&mut app);
    // Media title (MPRIS "Now playing") follows the clip under the playhead.
    let mut last_media_title: Option<String> = None;
    // When the playhead was last seen moving, for the idle flush below.
    let mut playhead_moving: Option<Instant> = None;

    loop {
        if let Ok((width, _)) = crossterm::terminal::size() {
            app.note_terminal_width(width);
        }
        let st = player.state();
        app.sync(&st);

        // A live server is the single writer; poll its revision so an agent
        // edit appears without waiting for a file stamp.
        if matches!(app.mode, Mode::Normal) {
            match app.project.poll_remote() {
                Ok(true) => {
                    adopt_remote_change(&mut app);
                    app.set_message("adopted changes from the server");
                }
                Ok(false) => {}
                Err(e) => app.fail(&format!("server refresh failed: {e}")),
            }
        }

        // A shell may have written the shared files (`nile split`,
        // `nile seek`, `nile yank`) — adopt it before anything of our own,
        // so the next save can't clobber it. Modes hold indices into the
        // current state, so the reload waits for Normal.
        if watch_foreign(&mut app) {
            match reload_project(&mut app, &player, true) {
                Ok(()) => app.set_message("adopted changes from the shell"),
                Err(e) => app.fail(&format!("reload failed: {e}")),
            }
        }

        if app.reload_requested {
            app.reload_requested = false;
            match reload_project(&mut app, &player, false) {
                Ok(()) => app.set_message("timeline reloaded"),
                Err(e) => app.fail(&format!("reload failed: {e}")),
            }
        }

        // A finished worker reports in (export, or an importer that just
        // rewrote the project).
        poll_job(&mut app, &player);
        poll_import(&mut app, &player);
        poll_preview(&mut app, &player);
        poll_waveforms(&mut app);
        poll_keyframes(&mut app);
        poll_thumbnails(&mut app);
        poll_filmstrips(&mut app);
        start_filmstrips(&mut app);
        poll_jobs(&mut app);

        // The stored playhead follows the transport: after a moment of
        // stillness, write where the cursor landed (`nile seek` reads it).
        // Diffing here catches every mover — keys, mpv playback, undo —
        // without instrumenting each handler.
        if playhead_moved(&app) {
            playhead_moving = Some(Instant::now());
        } else if let Some(since) = playhead_moving
            && since.elapsed() >= PLAYHEAD_FLUSH_IDLE
        {
            playhead_moving = None; // one shot; a failure retries on the next move
            match persist_playhead(&mut app) {
                Ok(true) => {}
                // A shell write landed mid-flight: adopt it next tick.
                Ok(false) => app.reload_pending = true,
                Err(e) => app.fail(&format!("save failed: {e}")),
            }
        }

        // Keep the desktop's "Now playing" in sync with the clip playing.
        if st.file_loaded {
            let current = clip_under(&app.project, app.playhead, app.active())
                .map(|c| {
                    app.project
                        .asset(c.asset)
                        .and_then(|a| a.path.file_name().map(|n| n.to_string_lossy().into_owned()))
                        .unwrap_or_else(|| "clip".to_string())
                })
                .unwrap_or_else(|| "gap".to_string());
            let title = format!("{current} — nile");
            if last_media_title.as_deref() != Some(title.as_str()) {
                player.set_media_title(&title);
                last_media_title = Some(title);
            }
        }

        if app.quit {
            break;
        }

        // `a` in the pool asks for the import picker. The event loop owns
        // the terminal, so the handoff happens here rather than in the key
        // handler: restore cooked mode, let yazi take over the tty, then
        // initialise ratatui again.
        if std::mem::take(&mut app.pending_import_picker) {
            if app.job.is_some() || app.import_job.is_some() {
                app.set_message("a job is already running — wait for it");
            } else if import_picker::yazi_available() {
                let start = app.import_start_dir();
                ratatui::restore();
                let picked = import_picker::run_yazi(&start);
                terminal = ratatui::init();
                terminal.clear()?;
                match picked {
                    Ok(import_picker::Picked { paths, cwd }) => {
                        if let Some(dir) = cwd.or_else(|| {
                            paths
                                .first()
                                .and_then(|p| p.parent())
                                .map(|p| p.to_path_buf())
                        }) {
                            app.last_import_dir = Some(dir);
                        }
                        if !paths.is_empty() {
                            match start_import(&mut app, paths) {
                                Ok(notice) => app.set_message(&notice),
                                Err(e) => app.fail(&e),
                            }
                        }
                    }
                    Err(e) => app.fail(&format!("import picker: {e} — use :import")),
                }
            } else {
                open_import_fallback(&mut app);
            }
        }

        terminal.draw(|f| render(f, &app))?;

        if event::poll(Duration::from_millis(50))?
            && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            handle_key(&mut app, &player, key);
        }

        if st.dead {
            app.exit_message = Some("mpv monitor closed — exiting".to_string());
            break;
        }
    }

    // Quitting right after a move keeps the cursor where it was left.
    if playhead_moving.is_some()
        && let Err(e) = persist_playhead(&mut app)
    {
        crate::log::line(&format!("playhead save failed on exit: {e}"));
    }
    app.save_session_state();

    ratatui::restore();
    if let Some(msg) = app.exit_message {
        crate::say!("{msg}");
    }
    Ok(())
}

/// Whether the live playhead has moved off the stored one — compared in
/// **frames**, because the two floats are computed by different paths and
/// can differ in the last ulp (a float compare would re-trigger the flush
/// forever).
fn playhead_moved(app: &App) -> bool {
    let fps = app.project.fps.as_ref();
    frame_of(fps, app.playhead) != frame_of(fps, secs(&app.project.playhead))
}

/// Write the session playhead into the project and save it — the stored
/// cursor `nile seek` reads. Called after edits, by `:seek`, and by the
/// transport's idle flush.
///
/// `Ok(true)` = written; `Ok(false)` = a shell got there first, so nothing
/// was written (the caller adopts the file instead — we never clobber).
/// A register-only change does not block the stored playhead.
fn persist_playhead(app: &mut App) -> anyhow::Result<bool> {
    if app.project_changed() {
        return Ok(false);
    }
    // Remote set_playhead returns the server's cursor on failure, so adopting
    // the return value stops a poisoned cursor from retrying every flush.
    app.playhead = app.project.set_playhead(app.playhead);
    app.project.save_project()?;
    app.note_project();
    Ok(true)
}

/// Drop cache entries for assets no longer in the pool. A new asset takes the
/// id one past the highest (`next_asset_id`), so without this a newly imported
/// asset draws the removed one's waveform / thumbnail, and `J`/`K` walk its
/// keyframes.
/// `reload_project` clears the maps outright (the media may have changed on
/// disk); an in-app edit only needs the dead ids gone.
fn forget_missing_assets(app: &mut App) {
    let ids: std::collections::BTreeSet<u32> = app.project.media.iter().map(|a| a.id).collect();
    app.waveforms.retain(|id, _| ids.contains(id));
    app.waveform_failed.retain(|id| ids.contains(id));
    app.keyframes.retain(|id, _| ids.contains(id));
    app.thumbnails.retain(|id, _| ids.contains(id));
    app.filmstrips.retain(|key, _| ids.contains(&key.asset));
    app.filmstrip_failed.retain(|key| ids.contains(&key.asset));
    app.pool_marks.retain(|id, _| ids.contains(id));
}

/// Decide what to do about a foreign write to the shared files: adopt it
/// now (Normal mode), or hold it until the mode ends — modes hold indices
/// into the current state. Returns whether a reload should run now.
fn watch_foreign(app: &mut App) -> bool {
    let foreign = app.external_change();
    if foreign && !matches!(app.mode, Mode::Normal) {
        app.reload_pending = true;
        return false;
    }
    if !foreign && !app.reload_pending {
        return false;
    }
    // Normal mode with something to adopt (just arrived, or held earlier).
    app.reload_pending = false;
    true
}

/// Adopt a server project change: the server owns the cursor, so take its
/// playhead (a sequence switch or a shorter timeline makes the old one
/// stale), clamp the active track and rebuild the monitor.
fn adopt_remote_change(app: &mut App) {
    app.active_track = app
        .active_track
        .min(app.project.timeline.tracks.len().saturating_sub(1));
    app.playhead = secs(&app.project.playhead);
    app.follow_timeline();
    reset_render_caches(app);
    start_preview(app);
}

fn reset_render_caches(app: &mut App) {
    app.waveforms.clear();
    app.waveform_failed.clear();
    app.wave_job = None;
    app.keyframes.clear();
    app.keyframe_job = None;
    app.thumbnails.clear();
    app.thumb_job = None;
    app.filmstrips.clear();
    app.filmstrip_failed.clear();
    app.filmstrip_job = None;
    forget_missing_assets(app);
    // Every report was evaluated against the project we just replaced.
    app.checks.clear();
}

/// Reload the project (and its undo history) from disk and rebuild the
/// preview. A **user** reload (`R`) keeps the live playhead; adopting a
/// foreign write (`nile seek`, an edit in another window) also adopts that
/// file's playhead.
fn reload_project(app: &mut App, _player: &dyn Mpv, adopt_playhead: bool) -> anyhow::Result<()> {
    if app.project.is_remote() {
        app.project.refresh()?;
        app.active_track = app
            .active_track
            .min(app.project.timeline.tracks.len().saturating_sub(1));
        if adopt_playhead {
            app.playhead = secs(&app.project.playhead);
        } else {
            app.playhead = app.playhead.clamp(0.0, app.last_frame().max(0.0));
        }
        app.reload_pending = false;
        app.follow_timeline();
        reset_render_caches(app);
        start_preview(app);
        return Ok(());
    }
    let path = app.project.path().to_path_buf();
    let project = Project::load(&path)?;
    let histories = Histories::load_project(&path).unwrap_or_default();
    app.project = Session::from_histories(project, histories, path);
    app.active_track = app
        .active_track
        .min(app.project.timeline.tracks.len().saturating_sub(1));
    if adopt_playhead {
        // A shell may have moved it (`nile seek`); adopt that cursor.
        app.playhead = secs(&app.project.playhead);
    } else {
        // A manual reload keeps the cursor; just clamp it into the new
        // timeline if an edit shortened it.
        app.playhead = app.playhead.clamp(0.0, app.last_frame().max(0.0));
    }
    // Everything on disk is ours again.
    app.note_seen();
    app.reload_pending = false;
    app.follow_timeline();
    // Re-key both caches against the reloaded timeline; a dropped receiver
    // simply discards a stale worker's results.
    reset_render_caches(app);
    // The monitor rebuilds off-thread (a cold proxy could take seconds).
    start_preview(app);
    Ok(())
}

mod keys;

use keys::handle_key;

use keys::extend::clamp_extend;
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

/// Snapshot the pool's selected asset and preview clock for the next open.
fn remember_pool(app: &mut App) {
    let (sel, pos) = match &app.mode {
        Mode::Pool(p) => (p.sel, p.pos),
        _ => return,
    };
    app.last_pool_sel = sel;
    app.last_pool_pos = pos;
    app.last_pool_asset = app.project.media.get(sel).map(|a| a.id);
}

/// Pool-state accessors. `Mode::Pool` is `Copy`, so these take/return owned
/// values and each borrow ends at the statement. That is what lets pool
/// handlers stay `&mut App` while also touching `project`/`history` — a helper
/// returning `&mut PoolState` would borrow all of `App` and collide.
fn is_pool(app: &App) -> bool {
    matches!(app.mode, Mode::Pool(_))
}

fn pool_sel(app: &App) -> Option<usize> {
    match &app.mode {
        Mode::Pool(p) => Some(p.sel),
        _ => None,
    }
}

fn set_pool_sel(app: &mut App, sel: usize) {
    if let Mode::Pool(p) = &mut app.mode {
        p.sel = sel;
    }
}

fn pool_pos(app: &App) -> f64 {
    match &app.mode {
        Mode::Pool(p) => p.pos,
        _ => 0.0,
    }
}

fn set_pool_pos(app: &mut App, pos: f64) {
    if let Mode::Pool(p) = &mut app.mode {
        p.pos = pos;
    }
}

fn pool_resume(app: &App) -> f64 {
    match &app.mode {
        Mode::Pool(p) => p.resume,
        _ => 0.0,
    }
}

fn is_fx(app: &App) -> bool {
    matches!(app.mode, Mode::Fx(_))
}

/// Whether the server-owned job queue panel owns the info area.
fn is_jobs(app: &App) -> bool {
    matches!(app.mode, Mode::Jobs(_))
}

/// A copy of the panel state: the handlers mutate `app` (and call
/// `run_action`), so a `&mut FxState` borrow would collide with the rest.
fn fx_state(app: &App) -> Option<&FxState> {
    match &app.mode {
        Mode::Fx(st) => Some(st),
        _ => None,
    }
}

fn fx_state_mut(app: &mut App) -> Option<&mut FxState> {
    match &mut app.mode {
        Mode::Fx(st) => Some(st),
        _ => None,
    }
}

fn set_fx_sel(app: &mut App, sel: usize) {
    if let Some(st) = fx_state_mut(app) {
        st.sel = sel;
    }
}

fn set_fx_form(app: &mut App, form: Option<FxForm>) {
    if let Some(st) = fx_state_mut(app) {
        st.form = form;
    }
}

/// Keep the cursor on a row after an edit shrank the list.
fn clamp_fx_sel(app: &mut App) {
    let Some(st) = fx_state(app) else { return };
    let n = fx_clip(app).map_or(0, |c| c.effects.len());
    let sel = st.sel.min(n.saturating_sub(1));
    set_fx_sel(app, sel);
}

/// The clip with `id` on any track — clip ids are unique across the timeline.
fn clip_by_id(project: &Project, id: u32) -> Option<&Clip> {
    project
        .timeline
        .tracks
        .iter()
        .flat_map(|t| t.segments.iter())
        .find_map(|seg| match seg {
            TimelineSegment::Clip(c) if c.id == id => Some(c),
            _ => None,
        })
}

fn fx_clip(app: &App) -> Option<&Clip> {
    let st = fx_state(app)?;
    clip_by_id(&app.project, st.clip)
}

// ------------------------------------------------------------ io commands

/// The clip ending exactly at `t` — the left neighbour at a cut whose right
/// side is a gap (where `clip_under` finds no clip).
fn clip_ending_at(project: &Project, t: f64, ti: usize) -> Option<&Clip> {
    let track = project.timeline.track(ti)?;
    let mut acc = 0.0;
    for seg in &track.segments {
        acc += secs(&seg.duration());
        if (acc - t).abs() < 1e-6 {
            return match seg {
                TimelineSegment::Clip(c) => Some(c),
                _ => None,
            };
        }
    }
    None
}

// ------------------------------------------------------------ extend mode

mod actions;

use actions::clip_under;

// ------------------------------------------------------------ edit plumbing

// ------------------------------------------------------------ extend mode

// ------------------------------------------------------------ rendering

/// How long a preview build runs before the status row announces it. A warm
/// cache (or a no-proxy timeline) finishes in milliseconds; without this every
/// edit flashed `building preview…` for a frame.
const PREVIEW_NOTICE_DELAY: Duration = Duration::from_millis(200);

#[cfg(test)]
mod tests;
