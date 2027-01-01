//! mpv IPC parsing, reader thread and load/audio correlation. Kept beside
//! `mpv.rs` so the process/argv surface stays small.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::Deserialize;

use super::PlaybackState;

/// Either a response to one of our commands, or an event.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(super) enum IpcMessage {
    Response {
        error: String,
        #[serde(default)]
        request_id: Option<u64>,
        #[serde(default)]
        data: Option<serde_json::Value>,
    },
    Event {
        event: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        data: Option<serde_json::Value>,
        #[serde(default)]
        reason: Option<String>,
        #[serde(default)]
        playlist_entry_id: Option<u64>,
    },
}

/// Pending audio masters correlated to mpv loads. A `loadfile` request gets a
/// `request_id`; its success response carries the assigned
/// `playlist_entry_id`. `start-file` announces the entry mpv is actually
/// loading; `file-loaded` (which carries no entry id) consumes that entry's
/// master; `end-file` discards a failed or superseded entry's master because
/// mpv emits no `file-loaded` for it.
#[derive(Default)]
pub(super) struct LoadState {
    next_request: u64,
    requests: HashMap<u64, Option<PathBuf>>,
    entries: HashMap<u64, Option<PathBuf>>,
    current: Option<u64>,
}

impl LoadState {
    pub(super) fn queue_request(&mut self, audio: Option<&Path>) -> u64 {
        self.next_request += 1;
        self.requests
            .insert(self.next_request, audio.map(Path::to_path_buf));
        self.next_request
    }

    fn on_response(
        &mut self,
        request_id: Option<u64>,
        error: &str,
        data: Option<&serde_json::Value>,
    ) {
        let Some(id) = request_id else { return };
        let Some(audio) = self.requests.remove(&id) else {
            return;
        };
        if error != "success" {
            return;
        }
        let Some(entry) = data
            .and_then(|d| d.get("playlist_entry_id"))
            .and_then(serde_json::Value::as_u64)
        else {
            return;
        };
        self.entries.insert(entry, audio);
    }

    fn on_start(&mut self, entry: Option<u64>) {
        if let Some(entry) = entry {
            self.entries.retain(|id, _| *id == entry);
            self.current = Some(entry);
        }
    }

    fn take_loaded(&mut self) -> Option<PathBuf> {
        let audio = self
            .current
            .and_then(|id| self.entries.remove(&id))
            .flatten();
        self.entries.clear();
        audio
    }

    fn on_end(&mut self, entry: Option<u64>) {
        if let Some(entry) = entry {
            self.entries.remove(&entry);
            if self.current == Some(entry) {
                self.current = None;
            }
        }
    }
}

pub(super) fn read_loop(
    stream: UnixStream,
    mut writer: UnixStream,
    state: Arc<Mutex<PlaybackState>>,
    loads: Arc<Mutex<LoadState>>,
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
                    IpcMessage::Response {
                        error,
                        request_id,
                        data,
                    } => {
                        if error != "success" {
                            st.last_error = Some(error.clone());
                        }
                        if let Ok(mut loads) = loads.lock() {
                            loads.on_response(request_id, &error, data.as_ref());
                        }
                    }
                    IpcMessage::Event {
                        event,
                        name,
                        data,
                        reason,
                        playlist_entry_id,
                    } => match event.as_str() {
                        "property-change" => apply_property(&mut st, name.as_deref(), data),
                        "start-file" => {
                            begin_load(&mut st);
                            if let Ok(mut loads) = loads.lock() {
                                loads.on_start(playlist_entry_id);
                            }
                        }
                        "file-loaded" => {
                            st.file_loaded = true;
                            let audio = loads.lock().ok().and_then(|mut loads| loads.take_loaded());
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
                            if let Ok(mut loads) = loads.lock() {
                                loads.on_end(playlist_entry_id);
                            }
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
pub(super) fn begin_load(st: &mut PlaybackState) {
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
