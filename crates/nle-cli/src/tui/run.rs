//! The live event loop and the `--dump` renderer: the only code that owns a
//! terminal, a scratch directory, or a monitor-less `App`.

use nle_store::prelude::*;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use anyhow::Context;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use nle_core::{Histories, Project, frame_of, track_label};
use nle_store::load_register_without_migration;

use crate::mpv::{Mpv, PlaybackState};
use crate::session::Session;
use crate::session::lock::{Owner, SessionLock};

use super::actions::clip_under;
use super::import_picker;
use super::jobs::{
    ensure_preview_scope, maybe_still, poll_filmstrips, poll_import, poll_job, poll_jobs,
    poll_keyframes, poll_preview, poll_still, poll_stream, poll_thumbnails, poll_waveforms,
    start_filmstrips, start_import, start_preview,
};
use super::keys::{handle_key, handle_mouse};
use super::motion::secs;
use super::panels::render;
use super::{
    App, Mode, adopt_remote_change, open_import_fallback, persist_playhead, playhead_moved,
    reload_project, view_state, watch_foreign,
};

// ------------------------------------------------------------ event loop

/// How long the transport must be still before the session playhead is
/// written to the project. Long enough that holding `l` or playing back
/// doesn't write a project file per frame; short enough that a shell sees
/// where the cursor is shortly after it stops moving.
const PLAYHEAD_FLUSH_IDLE: Duration = Duration::from_millis(1000);

/// Advance the idle-flush clock for one loop tick. A live cursor change
/// restamps the timer; once the live cursor has been still for `idle` and the
/// stored one differs, return true so the caller persists it. While extend
/// mode previews an out-of-range cursor, hold the flush until the mode exits.
pub(crate) fn playhead_flush_due(
    app: &App,
    last_live: &mut f64,
    moving: &mut Option<Instant>,
    now: Instant,
    idle: Duration,
) -> bool {
    let fps = app.project.fps.as_ref();
    let changed = frame_of(fps, app.playhead) != frame_of(fps, *last_live);
    *last_live = app.playhead;
    if changed {
        *moving = Some(now);
        return false;
    }
    if matches!(app.mode, Mode::Extend(_)) {
        return false;
    }
    if moving.is_some_and(|since| now.duration_since(since) >= idle) {
        *moving = None;
        return playhead_moved(app);
    }
    false
}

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
pub(crate) fn dump_with_dir(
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
    // `Document::save` clamps every write; the dump's raw copy must too, or
    // a valid-but-unclamped project would render (and re-save) a clip reading
    // past EOF. Clamp a clone: the caller's project and its file stay as they
    // were. Unlike `Document::save`, do not bump the revision: this copy is
    // discarded, so nothing ever compares it.
    let mut copy_project = project.clone();
    nle_core::edit::clamp_project_all(&mut copy_project);
    copy_project
        .save(&copy)
        .with_context(|| format!("saving the dump copy at {}", copy.display()))?;
    let mut app = App::new(copy_project, copy);
    // Open where `nile seek` (or the last session) left the playhead, just
    // like the live loop; restored viewport state must not hide its marker.
    app.playhead = secs(&app.project.playhead);
    // Bring the session state along (undo depth, the register) so the dump
    // shows the same thing. Read the source sidecars directly — not
    // `Histories::load_project`, whose legacy migration would write — and let
    // every save land in the scratch copy's state dir.
    app.project.set_histories(
        Histories::load_without_migration(&path)
            .with_context(|| format!("loading history for {}", path.display()))?,
    );
    app.project
        .set_register(load_register_without_migration(&path));
    apply_session_state(&mut app, view_state::load(&path));
    // The handlers guard on this (mpv "loaded"); the dump has no monitor.
    app.loaded = true;
    app.note_terminal_width(size.0);
    let player = NullMpv;
    let mut chars = keys.chars().peekable();
    while let Some(k) = chars.next() {
        let code = match k {
            '\\' => match chars.peek().copied() {
                Some('n') => {
                    chars.next();
                    KeyCode::Enter
                }
                Some('e') => {
                    chars.next();
                    KeyCode::Esc
                }
                _ => KeyCode::Char('\\'),
            },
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
/// re-enabling the extractor. An empty timeline gets the import hint on open.
pub(crate) fn enable_live_monitor(app: &mut App) {
    app.preview_enabled = true;
    if !crate::preview::has_material(&app.project) {
        app.set_message("empty timeline — a to import, :import PATH");
    }
}

/// A live local TUI is a writer, so it owns the same session lock as
/// `nile serve`; an attached TUI is already serialized by its server. Split
/// from `run` so the decision is testable without a terminal.
pub(crate) fn lock_live_tui(session: &Session) -> anyhow::Result<Option<SessionLock>> {
    lock_for_tui(session.path(), session.is_remote())
}

pub(super) fn lock_for_tui(
    project_path: &Path,
    remote: bool,
) -> anyhow::Result<Option<SessionLock>> {
    if remote {
        return Ok(None);
    }
    SessionLock::acquire(project_path, Owner::Tui).map(Some)
}

fn sync_title(app: &App, loaded: bool, last_title: &mut Option<String>, player: &dyn Mpv) {
    if loaded {
        sync_media_title(&app.project, app.playhead, app.active(), last_title, player);
    }
}

/// Update the monitor's media title to the clip (or gap) under the playhead,
/// caching the last title so an unchanged clip sends no duplicate call.
pub(crate) fn sync_media_title(
    project: &Project,
    playhead: f64,
    active: usize,
    last_title: &mut Option<String>,
    player: &dyn Mpv,
) {
    let current = clip_under(project, playhead, active)
        .map(|c| {
            project
                .asset(c.asset)
                .and_then(|a| a.path.file_name().map(|n| n.to_string_lossy().into_owned()))
                .unwrap_or_else(|| "clip".to_string())
        })
        .unwrap_or_else(|| "gap".to_string());
    let title = format!("{current} — nile");
    if last_title.as_deref() != Some(title.as_str()) {
        player.set_media_title(&title);
        *last_title = Some(title);
    }
}

/// Enter the TUI's raw alternate screen and turn on mouse reporting. The
/// panic hook is installed once and wraps whatever hook was active, so the
/// import-picker handoff cannot nest hooks.
fn init_terminal() -> anyhow::Result<ratatui::DefaultTerminal> {
    use std::sync::Once;
    static HOOK: Once = Once::new();
    crossterm::terminal::enable_raw_mode().context("enabling raw mode")?;
    if let Err(error) = crossterm::execute!(
        std::io::stdout(),
        crossterm::terminal::EnterAlternateScreen,
        crossterm::event::EnableMouseCapture
    ) {
        let _ = crossterm::terminal::disable_raw_mode();
        let _ = crossterm::execute!(std::io::stdout(), crossterm::terminal::LeaveAlternateScreen);
        return Err(error).context("entering alternate screen");
    }
    let backend = ratatui::backend::CrosstermBackend::new(std::io::stdout());
    let terminal = match ratatui::Terminal::new(backend) {
        Ok(terminal) => terminal,
        Err(error) => {
            restore_terminal();
            return Err(error).context("creating the terminal");
        }
    };
    HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore_terminal();
            previous(info);
        }));
    });
    Ok(terminal)
}

fn restore_terminal() {
    let _ = crossterm::execute!(std::io::stdout(), crossterm::event::DisableMouseCapture);
    ratatui::restore();
}

/// One input poll: a key press goes through the key handler, and a mouse
/// cell is resolved against the full terminal rect (the same rect `render`
/// lays out) before the drag handler runs.
fn poll_event(app: &mut App, player: &dyn Mpv) -> anyhow::Result<()> {
    if event::poll(Duration::from_millis(50))? {
        match event::read()? {
            Event::Key(key) if key.kind == KeyEventKind::Press => handle_key(app, player, key),
            Event::Mouse(mouse) => {
                if let Ok((width, height)) = crossterm::terminal::size() {
                    let area = ratatui::layout::Rect::new(0, 0, width, height);
                    handle_mouse(app, mouse, area);
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Drop guard for the terminal session: any `?` error in `run` restores raw
/// mode, the alternate screen and mouse capture; an explicit suspend for the
/// import picker disarms it until resume.
pub(crate) struct TerminalRestore {
    active: bool,
    restore: fn(),
}

impl TerminalRestore {
    fn new() -> Self {
        Self {
            active: true,
            restore: restore_terminal,
        }
    }

    pub(crate) fn suspend(&mut self) {
        if self.active {
            (self.restore)();
            self.active = false;
        }
    }

    pub(crate) fn resume(&mut self) {
        self.active = true;
    }

    #[cfg(test)]
    pub(crate) fn with_restore(restore: fn()) -> Self {
        Self {
            active: true,
            restore,
        }
    }
}

impl Drop for TerminalRestore {
    fn drop(&mut self) {
        self.suspend();
    }
}

pub(crate) fn run<P: Mpv>(
    session: Session,
    player: P,
    _lock: Option<SessionLock>,
    stream_enabled: bool,
) -> anyhow::Result<()> {
    let mut terminal = init_terminal()?;
    let mut terminal_guard = TerminalRestore::new();
    let mut app = App::with_session(session);
    app.stream_enabled = stream_enabled;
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
    let mut last_live_playhead = app.playhead;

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
        poll_stream(&mut app, &player);
        ensure_preview_scope(&mut app);
        poll_still(&mut app, &player);
        maybe_still(&mut app);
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
        if playhead_flush_due(
            &app,
            &mut last_live_playhead,
            &mut playhead_moving,
            Instant::now(),
            PLAYHEAD_FLUSH_IDLE,
        ) {
            match persist_playhead(&mut app) {
                Ok(true) => {}
                // A shell write landed mid-flight: adopt it next tick.
                Ok(false) => app.reload_pending = true,
                Err(e) => app.fail(&format!("save failed: {e}")),
            }
        }

        // Keep the desktop's "Now playing" in sync with the clip playing.
        sync_title(&app, st.file_loaded, &mut last_media_title, &player);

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
                terminal_guard.suspend();
                let picked = import_picker::run_yazi(&start);
                terminal = init_terminal()?;
                terminal_guard.resume();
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

        poll_event(&mut app, &player)?;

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

    terminal_guard.suspend();
    if let Some(msg) = app.exit_message {
        crate::say!("{msg}");
    }
    Ok(())
}
