//! mpv as a programmable monitor: child process + JSON IPC client.
//!
//! mpv opens a unix socket (`--input-ipc-server`); we speak newline-framed
//! JSON: commands in (`{"command": [...]}`), events out. A reader thread
//! owns the receiving half of the socket and keeps a shared `PlaybackState`
//! fresh; the TUI reads it every tick and sends commands through a separate
//! cloned stream (readers and writers don't contend).

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Deserialize;
use thiserror::Error;

#[cfg(feature = "tui")]
use crate::rex;

#[derive(Debug, Error)]
pub enum MpvError {
    #[error("could not start mpv: {0}")]
    Spawn(#[from] std::io::Error),
    #[error("mpv's IPC socket never appeared at {0} — is another nile running?")]
    SocketTimeout(PathBuf),
    #[error("no temp directory short enough for mpv's IPC socket (sun_path limit): {0}")]
    SocketPath(PathBuf),
    #[error("{0}")]
    PaneUnavailable(String),
    #[error("{0}")]
    PaneStart(String),
    #[error("mpv IPC failed: {0}")]
    Ipc(String),
}

/// What the reader thread knows about playback. Read by the TUI every tick.
#[derive(Debug, Clone, Default)]
pub struct PlaybackState {
    /// mpv's reported position — for an EDL this is TIMELINE time. Seconds.
    pub time_pos: Option<f64>,
    /// Total length of the loaded timeline (seconds).
    pub duration: Option<f64>,
    pub paused: bool,
    /// A file finished loading and is ready for commands.
    pub file_loaded: bool,
    /// Playback reached the end (duration) — distinct from "paused on the
    /// last frame", which reports a position one frame before the end.
    pub eof: bool,
    /// The socket closed: mpv was closed or crashed.
    pub dead: bool,
    /// Last error mpv reported (e.g. loadfile failure).
    pub last_error: Option<String>,
}

/// `sun_path` is 104 bytes on macOS and 108 on Linux, including the NUL.
/// Stay a little below the smaller one.
const SOCKET_PATH_MAX: usize = 100;

fn socket_file(dir: &Path, pid: u32) -> PathBuf {
    dir.join(format!("nle-mpv-{pid}.sock"))
}

fn socket_fits(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().len() < SOCKET_PATH_MAX
}

/// The IPC socket path, falling back to `/tmp` when `TMPDIR` is too deep.
/// macOS's default `TMPDIR` is already ~70 bytes, so a deep subtree can push
/// the socket past `sun_path`: mpv then fails with `AF_UNIX path too long`
/// and nile waits for a socket that never appears.
fn socket_path_in(dirs: &[PathBuf], pid: u32) -> Result<PathBuf, MpvError> {
    for dir in dirs {
        let path = socket_file(dir, pid);
        if socket_fits(&path) {
            return Ok(path);
        }
    }
    let fallback = dirs.first().cloned().unwrap_or_else(std::env::temp_dir);
    Err(MpvError::SocketPath(socket_file(&fallback, pid)))
}

fn socket_path(pid: u32) -> Result<PathBuf, MpvError> {
    let mut dirs = vec![std::env::temp_dir(), PathBuf::from("/tmp")];
    dirs.dedup();
    socket_path_in(&dirs, pid)
}

/// The argv mpv is spawned with, socket path included. Pure data, so the
/// isolation guarantees are testable without an mpv binary.
///
/// `--no-config` keeps the user's `mpv.conf`, input bindings and Lua scripts
/// from changing monitor behaviour: nile needs an isolated config as much as
/// an isolated IPC socket. It also discards the user's `hwdec`/`vo`/`ao`, so
/// nile states its own `--hwdec=auto-safe`: the default is software decode,
/// and a user who had hardware decode would silently lose it. `auto-safe`
/// only picks drivers mpv considers safe and falls back to software.
/// Where mpv draws: its own window, or the current terminal via kitty graphics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Output {
    Window,
    KittyPane,
}

/// A Rex pane command starts with the executable; `spawn_args` only carries
/// mpv's flags (the windowed path gets the executable from `Command::new`).
fn mpv_command(args: Vec<String>) -> Vec<String> {
    let mut command = vec!["mpv".to_string()];
    command.extend(args);
    command
}

/// Run mpv behind the kitty temp-file relay. Rex's sandbox rejects SHM images
/// and Ghostty's inline replacement crawls; the relay decodes each direct
/// image, scales it down, and hands the terminal a temp file it reads and
/// unlinks. `columns`/`rows` are the pane's cell grid, so the reduced image is
/// stretched back over the pane.
fn relay_command(mut inner: Vec<String>, columns: u32, rows: u32) -> Vec<String> {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("nile"));
    let mut command = vec![
        exe.to_string_lossy().into_owned(),
        "kitty-relay".to_string(),
        "--columns".to_string(),
        columns.to_string(),
        "--rows".to_string(),
        rows.to_string(),
        "--".to_string(),
    ];
    command.append(&mut inner);
    command
}

/// Pin the kitty image to the pane's pixel box. Without these mpv falls back
/// to a 320x240 image when the split's PTY still reports 80x24.
fn kitty_size_args(width: u32, height: u32) -> Vec<String> {
    vec![
        format!("--vo-kitty-width={width}"),
        format!("--vo-kitty-height={height}"),
    ]
}

fn spawn_args(
    socket_path: &Path,
    window_title: &str,
    media_title: &str,
    output: Output,
) -> Vec<String> {
    let mut args = vec![
        "--no-config".to_string(),
        "--hwdec=auto-safe".to_string(),
        // Stdio stays inherited; --no-terminal is what keeps mpv off the TUI.
        "--no-terminal".to_string(),
        "--idle=yes".to_string(),         // stay alive before/after files
        "--keep-open=always".to_string(), // at EOF: pause at the end, don't quit
        "--pause".to_string(),            // start paused at 0
        "--hr-seek=yes".to_string(),      // every seek is frame-exact
        // EDL segment switches hiccup the audio chain; mpv's default
        // framedrop then SKIPS video frames to resync. Holding the
        // last frame reads far better than losing frames.
        "--framedrop=no".to_string(),
    ];
    match output {
        Output::Window => {
            // No blank window before the first preview load: the monitor
            // window opens with the first file instead of scaling the idle
            // 960x540 window to the screen.
            args.push("--force-window=no".to_string());
            // Preview files mix resolutions (720-px proxies, sequence-canvas
            // black filler, stills, 16:9 vs 9:16 sequences). mpv's default
            // auto-resize recentres at raw pixel sizes, which can exceed the
            // screen. Fit to the visible screen at the video aspect and keep
            // the window centred on every resize.
            args.push("--autofit=100%x100%".to_string());
            args.push("--geometry=50%:50%".to_string());
            args.push("--force-window-position=yes".to_string());
        }
        Output::KittyPane => {
            args.push("--force-window=no".to_string());
            args.push("--vo=kitty".to_string());
            // The terminal VO can trail 30 fps at a full-pane image, and the
            // base args hold frames to avoid EDL-switch skips. In the pane,
            // dropping late frames keeps audio and the clock in real time.
            args.push("--framedrop=vo".to_string());
            // nile drives every command over IPC. Terminal input would make
            // mpv enable mouse reporting, and the pane's tty echoes each
            // report as escape text over the image.
            args.push("--input-terminal=no".to_string());
        }
    }
    args.push(format!("--input-ipc-server={}", socket_path.display()));
    args.push(format!("--title={window_title}"));
    args.push(format!("--force-media-title={media_title}"));
    args
}

/// How the monitor process is owned.
enum Launch {
    /// A separate mpv window; nile is its parent.
    Window(Child),
    /// An mpv running inside a Rex pane; the `rex split --wait` client is our
    /// child, mpv is not.
    Pane(rex::RexPane),
}

/// A running mpv instance acting as the preview monitor.
pub struct MpvPlayer {
    launch: Launch,
    socket_path: PathBuf,
    writer: Mutex<UnixStream>,
    state: Arc<Mutex<PlaybackState>>,
    /// One FIFO entry per `loadfile` (including `None` for no master): mpv
    /// processes loadfile commands in order and emits one `file-loaded` per
    /// accepted load, so each event consumes its own load's audio master.
    pending_audio: Arc<Mutex<VecDeque<Option<PathBuf>>>>,
    reader: Option<std::thread::JoinHandle<()>>,
}

/// Why a launch did not reach a usable IPC connection.
enum Failure {
    Timeout,
    Exited,
    Io(std::io::Error),
}

/// Tear down a launch that never reached its IPC socket.
fn cleanup_failed(mut launch: Launch, socket_path: &Path, failure: Failure) -> MpvError {
    let _ = std::fs::remove_file(socket_path);
    let why = match &failure {
        Failure::Timeout => "socket timeout".to_string(),
        Failure::Exited => "monitor exited before its socket appeared".to_string(),
        Failure::Io(e) => e.to_string(),
    };
    match &mut launch {
        Launch::Window(child) => {
            let _ = child.kill();
            let _ = child.wait();
            match failure {
                Failure::Timeout => MpvError::SocketTimeout(socket_path.to_path_buf()),
                Failure::Exited => MpvError::Spawn(std::io::Error::other(
                    "monitor exited before its socket appeared",
                )),
                Failure::Io(e) => MpvError::Spawn(e),
            }
        }
        Launch::Pane(pane) => {
            let tail = rex::screen_tail(&pane.block_id, 20).or_else(|| {
                pane.stderr.lock().ok().map(|stderr| {
                    stderr
                        .lines()
                        .rev()
                        .take(20)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect::<Vec<_>>()
                        .join("\n")
                })
            });
            let _ = rex::close(&pane.block_id);
            let _ = pane.client.kill();
            let _ = pane.client.wait();
            let detail = match tail {
                Some(tail) if !tail.is_empty() => format!("{why}; pane output:\n{tail}"),
                _ => why,
            };
            MpvError::PaneStart(detail)
        }
    }
}

impl MpvPlayer {
    /// Spawn mpv in idle mode with an IPC socket and connect to it.
    ///
    /// `media_title` feeds `--force-media-title` — what mpv reports over
    /// MPRIS ("Now playing") and shows in the OSC; without it, an `edl://`
    /// URL leaks into the desktop's media indicator.
    pub fn spawn(window_title: &str, media_title: &str) -> Result<Self, MpvError> {
        let socket_path = socket_path(std::process::id())?;
        let _ = std::fs::remove_file(&socket_path); // stale socket from a crash
        let child = Command::new("mpv")
            .args(spawn_args(
                &socket_path,
                window_title,
                media_title,
                Output::Window,
            ))
            .spawn()?;
        Self::connect(socket_path, Launch::Window(child), Duration::from_secs(3))
    }

    /// Spawn mpv inside a Rex pane above the TUI, with kitty-graphics output.
    #[cfg(feature = "tui")]
    pub fn spawn_in_rex_pane(
        anchor: &str,
        window_title: &str,
        media_title: &str,
        cwd: &Path,
    ) -> Result<Self, MpvError> {
        let socket_path = socket_path(std::process::id())?;
        let _ = std::fs::remove_file(&socket_path);
        // Ask the anchor for its window metrics before the split: Rex reports
        // the new pane's PTY as 80x24, which makes mpv draw a 320x240 image.
        let pane = rex::pane_pixels(anchor);
        let mut args = spawn_args(&socket_path, window_title, media_title, Output::KittyPane);
        if let Some(pane) = pane {
            args.extend(kitty_size_args(pane.width, pane.height));
        }
        let (columns, rows) = pane.map_or((0, 0), |pane| (pane.columns, pane.rows));
        let command = relay_command(mpv_command(args), columns, rows);
        let pane = rex::split_above(anchor, cwd, &command).map_err(|e| {
            let _ = std::fs::remove_file(&socket_path);
            match e {
                rex::RexError::Unsupported | rex::RexError::NoAnchor | rex::RexError::NotFound => {
                    MpvError::PaneUnavailable(e.to_string())
                }
                other => MpvError::PaneStart(other.to_string()),
            }
        })?;
        Self::connect(socket_path, Launch::Pane(pane), Duration::from_secs(10))
    }

    fn connect(
        socket_path: PathBuf,
        mut launch: Launch,
        timeout: Duration,
    ) -> Result<Self, MpvError> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if socket_path.exists() {
                break;
            }
            let exited = match &mut launch {
                Launch::Window(child) => child.try_wait().ok().flatten(),
                Launch::Pane(pane) => pane.client.try_wait().ok().flatten(),
            };
            if exited.is_some() {
                return Err(cleanup_failed(launch, &socket_path, Failure::Exited));
            }
            if std::time::Instant::now() >= deadline {
                return Err(cleanup_failed(launch, &socket_path, Failure::Timeout));
            }
            std::thread::sleep(Duration::from_millis(30));
        }

        let stream = match UnixStream::connect(&socket_path) {
            Ok(s) => s,
            Err(e) => return Err(cleanup_failed(launch, &socket_path, Failure::Io(e))),
        };
        let reader_stream = match stream.try_clone() {
            Ok(s) => s,
            Err(e) => return Err(cleanup_failed(launch, &socket_path, Failure::Io(e))),
        };
        let reader_writer = match stream.try_clone() {
            Ok(s) => s,
            Err(e) => return Err(cleanup_failed(launch, &socket_path, Failure::Io(e))),
        };
        let state = Arc::new(Mutex::new(PlaybackState::default()));
        let pending_audio = Arc::new(Mutex::new(VecDeque::new()));
        let reader_state = Arc::clone(&state);
        let reader_pending = Arc::clone(&pending_audio);
        let reader = std::thread::spawn(move || {
            read_loop(reader_stream, reader_writer, reader_state, reader_pending)
        });
        Ok(Self {
            launch,
            socket_path,
            writer: Mutex::new(stream),
            state,
            pending_audio,
            reader: Some(reader),
        })
    }

    /// Subscribe to the properties the TUI cares about.
    pub fn observe(&self) -> Result<(), MpvError> {
        for (id, name) in [
            (1, "time-pos"),
            (2, "pause"),
            (3, "duration"),
            (4, "eof-reached"),
        ] {
            self.send(serde_json::json!(["observe_property", id, name]))?;
        }
        Ok(())
    }

    fn send(&self, command: serde_json::Value) -> Result<(), MpvError> {
        let mut writer = self
            .writer
            .lock()
            .map_err(|e| MpvError::Ipc(e.to_string()))?;
        writeln!(writer, "{}", serde_json::json!({ "command": command }))
            .map_err(|e| MpvError::Ipc(e.to_string()))
    }

    /// Load (or replace) the file to play. `url` may be an edl:// URI.
    /// `start` positions the playhead DURING the load (mpv seeks as it
    /// opens the file) — no race with the ready event, so edits restore
    /// the playhead reliably.
    pub fn load(&self, url: &str, start: Option<f64>) {
        self.load_audio(url, start, None);
    }

    fn load_audio(&self, url: &str, start: Option<f64>, audio: Option<&Path>) {
        if let Ok(mut st) = self.state.lock() {
            begin_load(&mut st);
        }
        queue_audio(&self.pending_audio, audio);
        let cmd = match start {
            Some(t) => serde_json::json!(["loadfile", url, "replace", 0, format!("start={t:.6}")]),
            None => serde_json::json!(["loadfile", url, "replace", 0]),
        };
        let _ = self.send(cmd);
    }

    pub fn toggle_pause(&self) {
        let _ = self.send(serde_json::json!(["cycle", "pause"]));
    }

    pub fn set_pause(&self, on: bool) {
        let _ = self.send(serde_json::json!(["set_property", "pause", on]));
    }

    pub fn seek_relative(&self, delta: f64) {
        let _ = self.send(serde_json::json!(["seek", delta, "relative"]));
    }

    pub fn seek_absolute(&self, target: f64) {
        let _ = self.send(serde_json::json!(["seek", target, "absolute"]));
    }

    /// Snapshot of the reader thread's knowledge.
    pub fn state(&self) -> PlaybackState {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Update what MPRIS / the OSC report as the media title.
    pub fn set_media_title(&self, title: &str) {
        let _ = self.send(serde_json::json!([
            "set_property",
            "force-media-title",
            title
        ]));
    }

    /// Ask mpv to exit cleanly.
    pub fn quit(&self) {
        let _ = self.send(serde_json::json!(["quit"]));
    }
}

/// The monitor interface the TUI drives. `MpvPlayer` is the real
/// implementation; tests use a fake that records calls, so input routing can
/// be unit-tested without an mpv process. `quit` is intentionally absent — the
/// TUI never calls it (the `Drop` impl does).
pub trait Mpv {
    fn state(&self) -> PlaybackState;
    fn load(&self, url: &str, start: Option<f64>);
    /// Load with an optional continuous external audio master. The default
    /// ignores `audio` for test doubles and single-source previews.
    fn load_with_audio(&self, url: &str, start: Option<f64>, audio: Option<&Path>) {
        let _ = audio;
        self.load(url, start);
    }
    fn set_pause(&self, on: bool);
    fn toggle_pause(&self);
    fn seek_absolute(&self, target: f64);
    fn seek_relative(&self, delta: f64);
    fn set_media_title(&self, title: &str);
}

impl Mpv for MpvPlayer {
    fn state(&self) -> PlaybackState {
        MpvPlayer::state(self)
    }
    fn load(&self, url: &str, start: Option<f64>) {
        MpvPlayer::load(self, url, start)
    }
    fn load_with_audio(&self, url: &str, start: Option<f64>, audio: Option<&Path>) {
        self.load_audio(url, start, audio);
    }
    fn set_pause(&self, on: bool) {
        MpvPlayer::set_pause(self, on)
    }
    fn toggle_pause(&self) {
        MpvPlayer::toggle_pause(self)
    }
    fn seek_absolute(&self, target: f64) {
        MpvPlayer::seek_absolute(self, target)
    }
    fn seek_relative(&self, delta: f64) {
        MpvPlayer::seek_relative(self, delta)
    }
    fn set_media_title(&self, title: &str) {
        MpvPlayer::set_media_title(self, title)
    }
}

impl Drop for MpvPlayer {
    fn drop(&mut self) {
        let pane_dead = matches!(self.launch, Launch::Pane(_))
            && self.state.lock().map(|s| s.dead).unwrap_or(false);
        if !pane_dead {
            self.quit();
        }
        match &mut self.launch {
            Launch::Window(child) => {
                // Give it a moment to exit on its own; kill as a fallback.
                for _ in 0..20 {
                    if matches!(child.try_wait(), Ok(Some(_))) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                if child.try_wait().map(|s| s.is_none()).unwrap_or(true) {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
            Launch::Pane(pane) => {
                if !pane_dead {
                    // mpv is not nile's child here: IPC `quit` was the
                    // shutdown signal, and Rex closes the kept-open pane.
                    for _ in 0..80 {
                        if matches!(pane.client.try_wait(), Ok(Some(_))) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    if let Err(e) = rex::close(&pane.block_id) {
                        crate::log::line(&format!("monitor pane close failed: {e}"));
                    }
                    for _ in 0..20 {
                        if matches!(pane.client.try_wait(), Ok(Some(_))) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    if pane.client.try_wait().map(|s| s.is_none()).unwrap_or(true) {
                        let _ = pane.client.kill();
                        let _ = pane.client.wait();
                    }
                }
                // A dead monitor leaves its pane open so the error survives.
            }
        }
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

// ------------------------------------------------------------- IPC parsing

/// Either a response to one of our commands, or an event.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum IpcMessage {
    Response {
        error: String,
    },
    Event {
        event: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        data: Option<serde_json::Value>,
        #[serde(default)]
        reason: Option<String>,
    },
}

fn queue_audio(pending: &Mutex<VecDeque<Option<PathBuf>>>, audio: Option<&Path>) {
    if let Ok(mut pending) = pending.lock() {
        pending.push_back(audio.map(Path::to_path_buf));
    }
}

fn read_loop(
    stream: UnixStream,
    mut writer: UnixStream,
    state: Arc<Mutex<PlaybackState>>,
    pending_audio: Arc<Mutex<VecDeque<Option<PathBuf>>>>,
) {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => {
                if let Ok(mut st) = state.lock() {
                    st.dead = true;
                }
                break;
            }
            Ok(_) => {
                let Ok(msg) = serde_json::from_str::<IpcMessage>(line.trim()) else {
                    continue;
                };
                let Ok(mut st) = state.lock() else { break };
                match msg {
                    IpcMessage::Response { error } => {
                        if error != "success" {
                            st.last_error = Some(error);
                        }
                    }
                    IpcMessage::Event {
                        event,
                        name,
                        data,
                        reason,
                    } => match event.as_str() {
                        "property-change" => apply_property(&mut st, name.as_deref(), data),
                        "file-loaded" => {
                            st.file_loaded = true;
                            let audio = pending_audio
                                .lock()
                                .ok()
                                .and_then(|mut pending| pending.pop_front())
                                .flatten();
                            if let Some(audio) = audio {
                                let path = audio.display().to_string();
                                let _ = writeln!(
                                    writer,
                                    "{}",
                                    serde_json::json!({
                                        "command": ["audio-add", path, "select"]
                                    })
                                );
                            }
                        }
                        "end-file" => {
                            begin_load(&mut st);
                            if let Some(r) = reason
                                && r != "eof"
                                && r != "stop"
                                && r != "redirect"
                            {
                                st.last_error = Some(format!("playback ended: {r}"));
                            }
                        }
                        _ => {}
                    },
                }
            }
        }
    }
}

/// A load request or end-file invalidates the previous file's clock: clear
/// the per-file fields so a failed load after EOF cannot leave stale eof or
/// position for the TUI to sync.
fn begin_load(st: &mut PlaybackState) {
    st.time_pos = None;
    st.duration = None;
    st.eof = false;
    st.file_loaded = false;
}

fn apply_property(st: &mut PlaybackState, name: Option<&str>, data: Option<serde_json::Value>) {
    match name {
        Some("time-pos") => st.time_pos = data.as_ref().and_then(|v| v.as_f64()),
        Some("duration") => st.duration = data.as_ref().and_then(|v| v.as_f64()),
        Some("pause") => st.paused = data.as_ref().and_then(|v| v.as_bool()).unwrap_or(false),
        Some("eof-reached") => st.eof = data.as_ref().and_then(|v| v.as_bool()).unwrap_or(false),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;

    fn read_loop_fixture(
        pending: VecDeque<Option<PathBuf>>,
    ) -> (
        Arc<Mutex<PlaybackState>>,
        UnixStream,
        BufReader<UnixStream>,
        std::thread::JoinHandle<()>,
    ) {
        let (nile_read, mpv_write) = UnixStream::pair().unwrap();
        let (nile_write, mpv_read) = UnixStream::pair().unwrap();
        let state = Arc::new(Mutex::new(PlaybackState::default()));
        let pending = Arc::new(Mutex::new(pending));
        let loop_state = Arc::clone(&state);
        let handle =
            std::thread::spawn(move || read_loop(nile_read, nile_write, loop_state, pending));
        (state, mpv_write, BufReader::new(mpv_read), handle)
    }

    fn read_command(reader: &mut impl BufRead) -> serde_json::Value {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        serde_json::from_str(line.trim()).unwrap()
    }

    #[test]
    fn socket_path_falls_back_to_tmp_when_tmpdir_is_too_deep() {
        let deep = PathBuf::from("/very/long").join("x".repeat(120));
        let short = PathBuf::from("/tmp");
        let path = socket_path_in(&[deep.clone(), short], 42).unwrap();
        assert_eq!(path, PathBuf::from("/tmp/nle-mpv-42.sock"));

        let all_deep = PathBuf::from("/").join("y".repeat(200));
        assert!(matches!(
            socket_path_in(&[all_deep], 42),
            Err(MpvError::SocketPath(_))
        ));
    }

    #[test]
    fn the_real_socket_path_fits_sun_path() {
        let path = socket_path(std::process::id()).unwrap();
        assert!(socket_fits(&path), "{}", path.display());
    }

    #[test]
    fn spawn_args_ignore_user_config() {
        let socket = PathBuf::from("/tmp/nle-mpv-42.sock");
        let args = spawn_args(&socket, "nile", "nile — preview", Output::Window);

        // User config (mpv.conf, input bindings, scripts) must not load: the
        // monitor's behaviour has to be the same on every machine. Hardware
        // decode is the one preference `--no-config` would silently drop, so
        // it is re-stated explicitly (and safely: software is the fallback).
        assert!(
            args.iter().any(|arg| arg == "--no-config"),
            "missing --no-config in {args:?}"
        );
        assert!(
            args.iter().any(|arg| arg == "--hwdec=auto-safe"),
            "missing --hwdec=auto-safe in {args:?}"
        );
        assert!(
            args.iter()
                .any(|arg| arg == "--input-ipc-server=/tmp/nle-mpv-42.sock")
        );
        assert!(
            args.iter().any(|arg| arg == "--force-window=no"),
            "the window branch opens its window on the first file, not blank: {args:?}"
        );
        for framed in [
            "--autofit=100%x100%",
            "--geometry=50%:50%",
            "--force-window-position=yes",
        ] {
            assert!(
                args.iter().any(|arg| arg == framed),
                "the window must fit and stay centred ({framed}): {args:?}"
            );
        }
        assert!(
            args.iter().any(|arg| arg == "--no-terminal"),
            "stdio is inherited, not captured; --no-terminal keeps mpv off the TUI: {args:?}"
        );
        for shared in [
            "--idle=yes",
            "--keep-open=always",
            "--pause",
            "--hr-seek=yes",
            "--framedrop=no",
        ] {
            assert!(
                args.iter().any(|arg| arg == shared),
                "missing {shared}: {args:?}"
            );
        }
    }

    #[test]
    fn a_loaded_file_adds_the_pending_audio_master() {
        // Two socket pairs: the loop reads mpv events from one and writes its
        // own commands to the other, exactly like the real plumbing.
        let (_, mut mpv_write, mut commands, handle) =
            read_loop_fixture(VecDeque::from([Some(PathBuf::from(
                "/tmp/preview.m4a",
            ))]));
        mpv_write
            .write_all(b"{\"event\":\"file-loaded\"}\n")
            .unwrap();
        let msg = read_command(&mut commands);
        assert_eq!(msg["command"][0], "audio-add");
        assert_eq!(msg["command"][1], "/tmp/preview.m4a");
        assert_eq!(msg["command"][2], "select");
        drop(mpv_write);
        let _ = handle.join();
    }

    #[test]
    fn end_file_clears_stale_position_and_eof() {
        let (state, mut mpv_write, _, handle) = read_loop_fixture(VecDeque::new());
        mpv_write
            .write_all(
                b"{\"event\":\"property-change\",\"name\":\"time-pos\",\"data\":12.5}\n\
                  {\"event\":\"property-change\",\"name\":\"duration\",\"data\":20.0}\n\
                  {\"event\":\"property-change\",\"name\":\"eof-reached\",\"data\":true}\n\
                  {\"event\":\"file-loaded\"}\n\
                  {\"event\":\"end-file\",\"reason\":\"error\"}\n",
            )
            .unwrap();
        drop(mpv_write);
        handle.join().unwrap();
        let st = state.lock().unwrap();
        assert_eq!(st.time_pos, None, "end-file clears the stale position");
        assert_eq!(st.duration, None, "end-file clears the stale duration");
        assert!(!st.eof, "end-file clears the stale EOF flag");
        assert!(!st.file_loaded);
        assert_eq!(
            st.last_error.as_deref(),
            Some("playback ended: error"),
            "an error end keeps its notice"
        );
    }

    #[test]
    fn a_second_load_before_file_loaded_keeps_its_audio() {
        let pending = Mutex::new(VecDeque::new());
        queue_audio(&pending, Some(Path::new("/tmp/first.m4a")));
        queue_audio(&pending, Some(Path::new("/tmp/second.m4a")));
        let (_, mut mpv_write, mut commands, handle) =
            read_loop_fixture(pending.into_inner().unwrap());
        mpv_write
            .write_all(b"{\"event\":\"file-loaded\"}\n{\"event\":\"file-loaded\"}\n")
            .unwrap();
        for want in ["/tmp/first.m4a", "/tmp/second.m4a"] {
            let msg = read_command(&mut commands);
            assert_eq!(msg["command"][0], "audio-add");
            assert_eq!(msg["command"][1], want, "each load keeps its own master");
            assert_eq!(msg["command"][2], "select");
        }
        drop(mpv_write);
        let _ = handle.join();
    }

    #[test]
    fn parses_property_change_events() {
        let json = r#"{"event":"property-change","id":1,"name":"time-pos","data":12.5}"#;
        let msg: IpcMessage = serde_json::from_str(json).unwrap();
        match msg {
            IpcMessage::Event {
                event, name, data, ..
            } => {
                assert_eq!(event, "property-change");
                assert_eq!(name.as_deref(), Some("time-pos"));
                assert_eq!(data.unwrap().as_f64(), Some(12.5));
            }
            _ => panic!("expected event"),
        }
    }

    #[test]
    fn parses_error_responses() {
        let json = r#"{"error":"loading failed","request_id":0}"#;
        let msg: IpcMessage = serde_json::from_str(json).unwrap();
        match msg {
            IpcMessage::Response { error } => assert_eq!(error, "loading failed"),
            _ => panic!("expected response"),
        }
    }

    #[test]
    fn ignores_unknown_lines() {
        assert!(serde_json::from_str::<IpcMessage>("not json").is_err());
    }

    #[test]
    fn state_defaults_are_sane() {
        let st = PlaybackState::default();
        assert!(!st.paused && !st.file_loaded && !st.dead);
        assert!(st.time_pos.is_none());
    }
}

#[test]
fn a_pane_command_starts_with_the_mpv_executable() {
    let socket = PathBuf::from("/tmp/nle-mpv-42.sock");
    let command = mpv_command(spawn_args(
        &socket,
        "nile",
        "nile — preview",
        Output::KittyPane,
    ));
    assert_eq!(command.first().map(String::as_str), Some("mpv"));
    assert!(command.iter().any(|arg| arg == "--vo=kitty"), "{command:?}");
    assert!(
        command.iter().any(|arg| arg == "--force-window=no"),
        "{command:?}"
    );
}

#[test]
fn kitty_pane_args_use_kitty_and_no_window() {
    let socket = PathBuf::from("/tmp/nle-mpv-42.sock");
    let args = spawn_args(&socket, "nile", "nile — preview", Output::KittyPane);
    assert!(args.iter().any(|arg| arg == "--vo=kitty"), "{args:?}");
    assert!(
        args.iter().any(|arg| arg == "--force-window=no"),
        "{args:?}"
    );
    assert!(
        !args.iter().any(|arg| arg == "--force-window=yes"),
        "a pane must not ask for a separate window: {args:?}"
    );
    for window_only in [
        "--autofit=100%x100%",
        "--geometry=50%:50%",
        "--force-window-position=yes",
    ] {
        assert!(
            !args.iter().any(|arg| arg == window_only),
            "a pane has no window to frame: {args:?}"
        );
    }
    assert!(
        args.iter().any(|arg| arg == "--input-terminal=no"),
        "a pane must not enable mouse reporting: {args:?}"
    );
    assert!(
        args.iter().any(|arg| arg == "--framedrop=vo"),
        "a pane must drop late frames instead of slowing playback: {args:?}"
    );
    assert!(
        !args.iter().any(|arg| arg == "--vo-kitty-use-shm=yes"),
        "Rex's sandbox rejects shared-memory kitty images: {args:?}"
    );
    assert!(
        args.iter()
            .any(|arg| arg == "--input-ipc-server=/tmp/nle-mpv-42.sock"),
        "{args:?}"
    );
}

#[test]
fn the_pane_command_runs_mpv_behind_the_relay() {
    let socket = PathBuf::from("/tmp/nle-mpv-42.sock");
    let inner = mpv_command(spawn_args(
        &socket,
        "nile",
        "nile — preview",
        Output::KittyPane,
    ));
    let command = relay_command(inner, 134, 31);
    assert!(!command[0].is_empty());
    assert_eq!(command[1], "kitty-relay");
    assert_eq!(command[2], "--columns");
    assert_eq!(command[3], "134");
    assert_eq!(command[4], "--rows");
    assert_eq!(command[5], "31");
    assert_eq!(command[6], "--");
    assert_eq!(command[7], "mpv");
    assert!(command.iter().any(|arg| arg == "--vo=kitty"), "{command:?}");
}

#[test]
fn kitty_size_args_pin_the_pane_pixels() {
    assert_eq!(
        kitty_size_args(2278, 1116),
        vec!["--vo-kitty-width=2278", "--vo-kitty-height=1116"]
    );
}
