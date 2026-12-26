//! The `:` line: the command grammar is the CLI grammar, so most lines turn
//! into an `Action` through `action::parse`. The few process-bound commands
//! (import, export, detect, EDL/OTIO) start a background job instead.
//!
//! The command families live beside this file; this module owns the help
//! text, the dispatch table and the command-line key handling.

use crossterm::event::{KeyCode, KeyEvent};

use nle_core::action::{self, Action, ParseDefaults, ParseError};

use crate::mpv::Mpv;

#[cfg(test)]
pub(crate) use self::annotation::marker_line;
pub(crate) use self::annotation::step_marker_key;
use self::annotation::{annotation_command, marker_command, note_command};
use self::cache::cache_command;
use self::import::{edl_import_command, otio_import_command};
use self::io::{add_command, detect_command, export_command, seek_command};
use self::media::{filmstrip_command, media_ls_command, show_command, track_ls_command};
use self::sequence::sequence_command;
use self::transcript::transcript_command;
use super::super::actions::{clip_under, run_action};
use super::super::history::open_history;
use super::super::intent::open_intents;
use super::super::jobs::open_jobs;
use super::super::keys::markers::open_markers;
use super::super::keys::pool::{leave_pool_command, restore_pool_command};
use super::super::{App, Mode};

mod annotation;
mod cache;
mod flags;
mod import;
mod io;
mod media;
mod sequence;
mod transcript;

#[cfg(test)]
pub(crate) use self::flags::split_paths;
pub(crate) use self::import::import_command;

/// The `:` commands, shown by `:help` and in the Command-mode cheat-sheet.
/// The edit commands are the CLI's, flag for flag (`--at` defaults to the
/// playhead here).
pub(crate) const COMMAND_HELP: &str = "commands — :trim-in|out · :split · :split-all · :gap · :transition · :effect · :text · :adjustment · :delete · :yank · :paste · :replace-range · :extend · :speed · :link · :unlink · :undo · :redo · :seek · :track · :sequence · :seq · :media · :cache · :filmstrip · :import · :add · :show · :purge · :detect · :edl-import · :otio-import · :annotation · :note · :marker · :markers · :transcript · :export · :jobs · :history · :intent · :reload · :w · :q";

/// The front-end's own (non-edit) commands: queries, imports, and the two
/// long renders. Everything the *model* can do is an [`Action`] above;
/// these need processes (ffprobe/ffmpeg) or print state. Same flags as
/// the CLI, via the shared tokenizer.
pub(crate) fn io_command(app: &mut App, player: &dyn Mpv, cmd: &str) -> Option<String> {
    let (verb, mut f) = match action::split_args(cmd) {
        Ok(v) => v,
        Err(e) => return Some(e.to_string()),
    };
    if app.project.is_remote()
        && matches!(
            verb.as_str(),
            "add" | "detect" | "edl-import" | "otio-import"
        )
    {
        return Some("server owns this project — stop `nile serve` first".to_string());
    }
    match verb.as_str() {
        "import" => Some(import_command(app, cmd)),
        "annotation" => Some(annotation_command(app, &mut f)),
        "marker" => marker_command(app, player, &mut f),
        "show" => Some(show_command(app)),
        "media" => Some(media_ls_command(app)),
        "track" => Some(track_ls_command(app)),
        "sequence" | "seq" => sequence_command(app, player, &mut f),
        "cache" => cache_command(app, &mut f),
        "filmstrip" => filmstrip_command(app, &mut f),
        "reload" => {
            app.reload_requested = true;
            None
        }
        "add" => add_command(app, player, &mut f),
        "jobs" => {
            // Leaving the pool must hand the monitor back to the timeline,
            // exactly like any other command typed there. The panel owns its
            // notice; returning None keeps it.
            leave_pool_command(app, player);
            open_jobs(app);
            None
        }
        "history" | "hist" => {
            leave_pool_command(app, player);
            open_history(app);
            None
        }
        "intent" | "intents" => {
            leave_pool_command(app, player);
            open_intents(app);
            None
        }
        "markers" => {
            leave_pool_command(app, player);
            open_markers(app);
            None
        }
        "transcript" => transcript_command(app, player, &mut f),
        "seek" => seek_command(app, player, &mut f),
        "export" => export_command(app, &mut f),
        "detect" => detect_command(app, &mut f),
        "edl-import" => edl_import_command(app, &mut f),
        "otio-import" => otio_import_command(app, &mut f),
        other => Some(format!("unknown command: {other}  (try :help)")),
    }
}

/// The `:` parser's defaults: the playhead, the active track, and the
/// clip under the playhead — so `:delete`, `:split`, `:speed` need no
/// `--at`/`--track`/`--clip` (the CLI passes every flag explicitly).
pub(crate) fn parse_defaults(app: &App) -> ParseDefaults {
    ParseDefaults {
        at: Some(app.playhead),
        track: app.active(),
        clip: clip_under(&app.project, app.playhead, app.active()).map(|c| c.id),
    }
}

/// Whether a `:` line only changes the view (never the timeline), so a line
/// opened from the pool can keep the panel instead of handing the monitor
/// back. Reads the same tokenizer/dispatch as `io_command`, so the verb
/// classification cannot drift from the grammar.
fn view_only(cmd: &str) -> bool {
    match action::split_args(cmd) {
        Ok((verb, _)) => verb == "filmstrip",
        // The tokenizer rejects a malformed line before the dispatcher can see
        // its verb (`:filmstrip --on`, an unterminated quote). It still belongs
        // to the view toggle: keep the syntax notice in the pool instead of
        // replacing it with "timeline reloaded". Only the first word must
        // match; the rest is the error being reported.
        Err(_) => cmd
            .split_whitespace()
            .next()
            .is_some_and(|verb| verb.eq_ignore_ascii_case("filmstrip")),
    }
}

pub(crate) fn command_key(app: &mut App, player: &dyn Mpv, buf: String, key: KeyEvent) {
    match key.code {
        KeyCode::Enter => {
            let cmd = buf.trim().to_string();
            let quitting = matches!(cmd.as_str(), "q" | "q!" | "quit" | "wq");
            // Decide before running: `run_command` may switch to the jobs panel.
            let keep_pool = app.command_from_pool.is_some() && view_only(&cmd);
            if let Some(msg) = run_command(app, player, &cmd) {
                app.set_message(&msg);
            }
            if !quitting
                && !matches!(
                    app.mode,
                    Mode::Jobs(_)
                        | Mode::History(_)
                        | Mode::Intents(_)
                        | Mode::Sequences(_)
                        | Mode::Markers(_)
                        | Mode::Transcript(_)
                )
            {
                // A view toggle from the pool leaves the panel (and the asset
                // preview) in place, so its notice is not overwritten by
                // "timeline reloaded". Every other command hands the monitor
                // back to the timeline.
                if !(keep_pool && restore_pool_command(app)) {
                    app.mode = Mode::Normal;
                    leave_pool_command(app, player);
                }
            }
            // else: keep the command text visible while exiting
        }
        KeyCode::Esc => {
            app.mode = Mode::Normal;
            leave_pool_command(app, player);
        }
        KeyCode::Backspace => {
            let mut b = buf;
            b.pop();
            app.mode = Mode::Command(b)
        }
        KeyCode::Tab => {
            if let Some(done) = super::complete::complete_path(&buf) {
                app.mode = Mode::Command(done.buffer);
                if let Some(note) = done.note {
                    app.set_message(&note);
                }
            } else {
                app.mode = Mode::Command(buf);
            }
        }
        KeyCode::Char(c) => app.mode = Mode::Command(buf + &c.to_string()),
        _ => app.mode = Mode::Command(buf),
    }
}

/// Run one `:cmd`, returning a notice for the commands that don't set one
/// themselves (built-ins and queries). Every edit is an [`Action`] — the
/// same values the keybinds and the CLI build — so the `:cmd` line and
/// `nile …` can't drift apart.
pub(crate) fn run_command(app: &mut App, player: &dyn Mpv, cmd: &str) -> Option<String> {
    match cmd {
        "" => None,
        "q" | "q!" | "quit" | "wq" => {
            app.quit = true;
            None
        }
        "w" | "write" => Some("edits save automatically — nothing to save".to_string()),
        "help" | "?" => Some(COMMAND_HELP.to_string()),
        cmd if cmd == "note" || cmd.starts_with("note ") => note_command(app, player, cmd),
        _ => match action::parse(cmd, &parse_defaults(app)) {
            Ok(action) => {
                // A new track becomes the active one (where the next
                // edit goes) — `:track add` used to do this inline.
                let is_add = matches!(action, Action::TrackAdd { .. });
                if run_action(app, player, &action) && is_add {
                    app.active_track = app.project.timeline.tracks.len().saturating_sub(1);
                    app.save_session_state();
                }
                None
            }
            // The verb is an edit, the arguments are not: a refusal.
            // `app.fail` already writes the notice; return None so
            // `command_key` does not write it a second time.
            Err(ParseError::Invalid(msg)) => {
                app.fail(&msg);
                None
            }
            // Not an edit action: the front-end's own (query/IO) commands.
            Err(ParseError::Unknown(_)) => io_command(app, player, cmd),
        },
    }
}
