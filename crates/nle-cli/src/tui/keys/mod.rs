//! Key dispatch: the Normal-mode table and the mode switch that routes a
//! key to pool, effects, extend or the command line.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use nle_core::action::{Action, GapLen, Target};
use nle_core::track_label;

use crate::mpv::Mpv;

use self::command::{command_key, step_marker_key};
use self::crop_keys::effect_keys_key;
use self::extend::{Side, enter_extend, enter_extend_side, extend_key};
use self::fx::{
    add_transition, fx_key, open_fx, open_transition_form, transition_form_key, transition_target,
};
use self::history::history_key;
use self::intent::intent_key;
use self::jobs::jobs_key;
use self::pool::{open_pool, pool_key};
use self::sequences::sequences_key;
use self::settings::settings_key;
use self::transcript::transcript_key;
use super::actions::{edit_delete, edit_yank, run_action, seek_clip_end};
use super::motion::{
    cut_points, half_frame, next_clip_start, next_cut, next_gap_start, prev_clip_start, prev_cut,
    prev_gap_start,
};
use super::sequences::open_sequences;
use super::{
    App, Mode, Pending, TransitionFocus, is_effect_keys, is_fx, is_history, is_intents, is_jobs,
    is_markers, is_pool, is_sequences, is_settings, is_transcript,
};

pub(crate) mod command;
pub(crate) mod complete;
pub(crate) mod crop_keys;
pub(crate) mod extend;
pub(crate) mod fx;
pub(crate) mod history;
pub(crate) mod intent;
pub(crate) mod jobs;
pub(crate) mod markers;
pub(crate) mod mouse;
pub(crate) mod pool;
pub(crate) mod sequences;
pub(crate) mod settings;
pub(crate) mod transcript;
pub(crate) mod visual;
use self::markers::markers_key;
pub(crate) use self::mouse::handle_mouse;

pub fn handle_key(app: &mut App, player: &dyn Mpv, key: KeyEvent) {
    // Any key press ends a mouse gesture: leaving Visual or entering another
    // mode must not let a stale Drag/Up rewrite the new selection.
    app.mouse_drag = None;
    // Ctrl-C quits even in raw mode (no SIGINT is generated). One guard for
    // every mode: the panels that grew later (command, pool, transition, fx)
    // each missed their own copy and the key went dead there.
    if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
        app.quit = true;
        return;
    }
    if matches!(app.mode, Mode::Command(_)) {
        let buf = match std::mem::replace(&mut app.mode, Mode::Normal) {
            Mode::Command(buf) => buf,
            _ => unreachable!("checked above"),
        };
        command_key(app, player, buf, key);
    } else if matches!(app.mode, Mode::Extend(_)) {
        extend_key(app, player, key);
    } else if matches!(app.mode, Mode::Visual(_)) {
        visual::visual_key(app, player, key);
    } else if is_pool(app) {
        pool_key(app, player, key);
    } else if matches!(app.mode, Mode::Transition(_)) {
        transition_form_key(app, player, key);
    } else if is_fx(app) {
        fx_key(app, player, key);
    } else if is_jobs(app) {
        jobs_key(app, player, key);
    } else if is_history(app) {
        history_key(app, player, key);
    } else if is_intents(app) {
        intent_key(app, player, key);
    } else if is_sequences(app) {
        sequences_key(app, player, key);
    } else if is_settings(app) {
        settings_key(app, player, key);
    } else if is_effect_keys(app) {
        effect_keys_key(app, player, key);
    } else if is_markers(app) {
        markers_key(app, player, key);
    } else if is_transcript(app) {
        transcript_key(app, player, key);
    } else {
        normal_key(app, player, key);
    }
}

/// Whether `code` completes the pending `gg` motion. Pure so the pool and
/// normal modes share one rule — and it is testable without a live mpv.
pub(crate) fn completes_gg(pending: Pending, code: KeyCode) -> bool {
    matches!((pending, code), (Pending::G, KeyCode::Char('g')))
}

/// Undo the last edit, restoring the playhead to where it was made.
pub(crate) fn do_undo(app: &mut App, player: &dyn Mpv) {
    run_action(app, player, &Action::Undo);
}

/// Redo the last undone edit.
pub(crate) fn do_redo(app: &mut App, player: &dyn Mpv) {
    run_action(app, player, &Action::Redo);
}

/// Add a digit to the pending vim count. Saturating is deliberate: an
/// overflow panicked in debug and wrapped to a different count in release
/// (`999999999999f` used to crash the TUI).
pub(crate) fn count_digit(app: &mut App, d: u32) {
    app.count = Some(app.count.unwrap_or(0).saturating_mul(10).saturating_add(d));
}

/// `D`: yank first, then ripple-delete; a refused yank means the register
/// belongs to the shell, so don't delete and overwrite its adoption notice.
fn edit_delete_ripple(app: &mut App, player: &dyn Mpv) {
    if edit_yank(app, player) {
        run_action(
            app,
            player,
            &Action::Delete {
                track: app.active(),
                target: Target::At(app.playhead),
                ripple: true,
            },
        );
    }
}

/// The catalog action toggling the active track's base-ripple sync. Building
/// it in one pure helper keeps the Normal-mode key a thin translation layer
/// and lets a test assert the exact `Action::TrackSync` the key runs.
pub(crate) fn active_track_sync_action(app: &App) -> Option<Action> {
    let track = app.active();
    let sync = app.project.timeline.track(track)?.sync;
    Some(Action::TrackSync { track, sync: !sync })
}

pub(crate) fn normal_key(app: &mut App, player: &dyn Mpv, key: KeyEvent) {
    let code = key.code;

    // Vim counts: digits build a multiplier; bare `0` jumps to the start.
    if let KeyCode::Char(c @ '0'..='9') = code {
        if c == '0' && app.count.is_none() {
            app.seek_to(player, 0.0);
            return;
        }
        let d = c.to_digit(10).unwrap_or(0);
        count_digit(app, d);
        return;
    }
    let had_count = app.count.is_some();
    let mult = app.count.take().unwrap_or(1);
    let eps = half_frame(&app.project);

    // Horizontal pan, vim-style page navigation. Ctrl-r stays with redo.
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        // None of these are pending-sequence starters, so they cancel `g`/`d`/
        // `y` before their early return.
        app.pending = Pending::None;
        match code {
            KeyCode::Char('b') => {
                app.pan_timeline(-0.5);
                return;
            }
            KeyCode::Char('f') => {
                app.pan_timeline(0.5);
                return;
            }
            // Ctrl-t: toggle thumbnails/strips without stealing t/T tracks.
            KeyCode::Char('t') => {
                app.toggle_filmstrips();
                return;
            }
            _ => {}
        }
    }

    // Second key of a two-key sequence.
    match (&app.pending, code) {
        (Pending::G, KeyCode::Char('g')) => {
            app.pending = Pending::None;
            app.seek_to(player, 0.0);
            return;
        }
        (Pending::D, KeyCode::Char('d')) => {
            app.pending = Pending::None;
            edit_delete(app, player);
            return;
        }
        (Pending::Y, KeyCode::Char('y')) => {
            app.pending = Pending::None;
            edit_yank(app, player);
            return;
        }
        _ => {}
    }

    normal_motion_key(app, player, code, mult, eps);
    normal_else_key(app, player, key, had_count, mult);

    // Any key other than a pending-sequence starter (or count digits)
    // cancels a pending two-key sequence.
    if !matches!(
        code,
        KeyCode::Char('g') | KeyCode::Char('d') | KeyCode::Char('y') | KeyCode::Char('0'..='9')
    ) {
        app.pending = Pending::None;
    }
}

/// Normal-mode motion/navigation keys (counts may multiply the step).
fn normal_motion_key(app: &mut App, player: &dyn Mpv, code: KeyCode, mult: u32, eps: f64) {
    match code {
        KeyCode::Char(' ') => play_pause_key(app, player),
        KeyCode::Char('h') => app.seek_rel(player, -(mult as f64)),
        KeyCode::Char('l') => app.seek_rel(player, mult as f64),
        KeyCode::Char('H') => app.seek_rel(player, -5.0 * mult as f64),
        KeyCode::Char('L') => app.seek_rel(player, 5.0 * mult as f64),
        KeyCode::Char('f') => {
            if app.guard_loaded() {
                app.step_playhead_by(1, mult);
                // Model-authoritative: move the monitor to the frame we
                // display, on the PROJECT grid. mpv's own `frame_step` walks
                // the source's grid instead, so a 24/59.94 clip would drift
                // the marker and the monitor apart (and jump the playhead on
                // the next play).
                app.seek_to(player, app.playhead);
            }
        }
        KeyCode::Char('F') => {
            if app.guard_loaded() {
                app.step_playhead_by(-1, mult);
                app.seek_to(player, app.playhead);
            }
        }
        // Timeline zoom: +/= in, - out, z fits. The playhead stays at the
        // same relative screen position while zooming.
        KeyCode::Char('+') | KeyCode::Char('=') => app.zoom_timeline(1.5),
        KeyCode::Char('-') => app.zoom_timeline(1.0 / 1.5),
        KeyCode::Char('z') => app.toggle_timeline_zoom(),
        KeyCode::Char('j') => {
            match next_cut(&cut_points(&app.project, app.active()), app.playhead, eps) {
                Some(t) => app.seek_to(player, t),
                None => app.set_message("no cut after the playhead"),
            }
        }
        KeyCode::Char('k') => {
            match prev_cut(&cut_points(&app.project, app.active()), app.playhead, eps) {
                Some(t) => app.seek_to(player, t),
                None => app.set_message("no cut before the playhead"),
            }
        }
        KeyCode::Char('w') => {
            match next_clip_start(&app.project, app.playhead, eps, app.active()) {
                Some(t) => app.seek_to(player, t),
                None => app.set_message("no clip after the playhead"),
            }
        }
        KeyCode::Char('b') => {
            match prev_clip_start(&app.project, app.playhead, eps, app.active()) {
                Some(t) => app.seek_to(player, t),
                None => app.set_message("no clip before the playhead"),
            }
        }
        KeyCode::Char('n') => match next_gap_start(&app.project, app.playhead, eps, app.active()) {
            Some(t) => app.seek_to(player, t),
            None => app.set_message("no gap after the playhead"),
        },
        KeyCode::Char('N') => match prev_gap_start(&app.project, app.playhead, eps, app.active()) {
            Some(t) => app.seek_to(player, t),
            None => app.set_message("no gap before the playhead"),
        },
        // `]`/`[` step between chapters. Same strict seek and notice as
        // `:marker next|prev` — one path, so the key cannot drift.
        KeyCode::Char(']') => step_marker_key(app, player, true),
        KeyCode::Char('[') => step_marker_key(app, player, false),
        KeyCode::Char('g') => app.pending = Pending::G,
        KeyCode::Char('d') => app.pending = Pending::D,
        KeyCode::Char('y') => app.pending = Pending::Y,
        _ => {}
    }
}

fn normal_else_key(app: &mut App, player: &dyn Mpv, key: KeyEvent, had_count: bool, mult: u32) {
    normal_edit_key(app, player, key.code, mult);
    normal_panel_key(app, player, key.code, key, had_count, mult);
}

/// Normal-mode editing keys.
fn normal_edit_key(app: &mut App, player: &dyn Mpv, code: KeyCode, mult: u32) {
    match code {
        KeyCode::Char('i') => {
            run_action(
                app,
                player,
                &Action::TrimIn {
                    track: app.active(),
                    at: app.playhead,
                    ripple: false,
                    target: None,
                },
            );
        }
        KeyCode::Char('I') => {
            run_action(
                app,
                player,
                &Action::TrimIn {
                    track: app.active(),
                    at: app.playhead,
                    ripple: true,
                    target: None,
                },
            );
        }
        KeyCode::Char('o') => {
            run_action(
                app,
                player,
                &Action::TrimOut {
                    track: app.active(),
                    at: app.playhead,
                    ripple: false,
                    target: None,
                },
            );
        }
        KeyCode::Char('O') => {
            run_action(
                app,
                player,
                &Action::TrimOut {
                    track: app.active(),
                    at: app.playhead,
                    ripple: true,
                    target: None,
                },
            );
        }
        // `c` is the NLE cut/split mnemonic; `C` cuts every track at once.
        // `s` opens the sequence switcher (the effects panel keeps its own
        // `c` crop / `s` scale).
        KeyCode::Char('c') => {
            run_action(
                app,
                player,
                &Action::Split {
                    track: app.active(),
                    at: app.playhead,
                },
            );
        }
        KeyCode::Char('C') => {
            run_action(app, player, &Action::SplitAll { at: app.playhead });
        }
        KeyCode::Char('s') => open_sequences(app),
        KeyCode::Char('_') => {
            run_action(
                app,
                player,
                &Action::InsertGap {
                    track: app.active(),
                    at: app.playhead,
                    len: GapLen::Frames(mult as i64),
                },
            );
        }
        KeyCode::Char('D') => edit_delete_ripple(app, player),
        KeyCode::Char('p') => {
            run_action(
                app,
                player,
                &Action::Paste {
                    track: app.active(),
                    at: app.playhead,
                    ripple: false,
                    segment: None,
                },
            );
        }
        KeyCode::Char('P') => {
            run_action(
                app,
                player,
                &Action::Paste {
                    track: app.active(),
                    at: app.playhead,
                    ripple: true,
                    segment: None,
                },
            );
        }
        _ => {}
    }
}

/// Normal-mode navigation/transport and panel-opening keys.
fn normal_panel_key(
    app: &mut App,
    player: &dyn Mpv,
    code: KeyCode,
    key: KeyEvent,
    had_count: bool,
    mult: u32,
) {
    match code {
        KeyCode::Char('S') => super::settings::open_settings(app),
        KeyCode::Char('v') => visual::enter_visual(app),
        KeyCode::Char('u') => do_undo(app, player),
        KeyCode::Char('M') => open_pool(app, player),
        // `m` opens marker mode; the list follows the playhead, so the
        // normal navigation keys keep working inside it.
        KeyCode::Char('m') => self::markers::open_markers(app),
        // `x` — the effects panel for the clip under the playhead, or the
        // transition menu when the playhead is inside a transition (a blend owns
        // no clip's effects).
        KeyCode::Char('x') => {
            if transition_target(app).is_some() {
                open_transition_form(app, None, None);
            } else {
                open_fx(app);
            }
        }
        // `X` — cross-dissolve at the boundary; a count is the duration in
        // frames (default 12). On an existing blend the same key opens the
        // transition menu, with the count pre-filled.
        KeyCode::Char('X') => {
            if transition_target(app).is_some() {
                open_transition_form(app, had_count.then_some(mult as i64), None);
            } else {
                add_transition(app, player, had_count.then_some(mult as i64));
            }
        }
        // `t`/`T` cycle the active track; `<N>t` jumps to track N (1-based).
        KeyCode::Char('t') => {
            let n = app.project.timeline.tracks.len();
            let idx = if had_count {
                (mult as usize).saturating_sub(1)
            } else {
                (app.active() + 1) % n.max(1)
            };
            set_active_track(app, idx);
        }
        KeyCode::Char('T') => {
            let n = app.project.timeline.tracks.len();
            let idx = if had_count {
                (mult as usize).saturating_sub(1)
            } else {
                (app.active() + n.max(1) - 1) % n.max(1)
            };
            set_active_track(app, idx);
        }
        // `a` toggles the active track's base-ripple sync; the model owns the
        // master refusal, notice and undo entry.
        KeyCode::Char('a') => {
            if let Some(action) = active_track_sync_action(app) {
                run_action(app, player, &action);
            }
        }
        KeyCode::Char('e') => enter_extend(app, player, false),
        KeyCode::Char('E') => enter_extend(app, player, true),
        KeyCode::Char('{') => enter_extend_side(app, player, Side::Right),
        KeyCode::Char('}') => enter_extend_side(app, player, Side::Left),
        KeyCode::Char('<') | KeyCode::Char(',') => seek_clip_end(app, player, true),
        KeyCode::Char('>') | KeyCode::Char('.') => seek_clip_end(app, player, false),
        KeyCode::Char('r') if key.modifiers.contains(KeyModifiers::CONTROL) => do_redo(app, player),
        KeyCode::Char('G') | KeyCode::Char('$') => app.seek_to(player, app.total()),
        KeyCode::Char('R') => app.reload_requested = true,
        KeyCode::Char('q') => app.quit = true,
        // `r` opens the speed prompt for the clip under the playhead; inside
        // a blend it opens the transition menu focused on the rate row.
        KeyCode::Char('r') => {
            if transition_target(app).is_some() {
                open_transition_form(app, None, Some(TransitionFocus::Rate));
            } else {
                app.mode = Mode::Command("speed ".to_string());
            }
        }
        KeyCode::Char(':') => app.mode = Mode::Command(String::new()),
        _ => {}
    }
}

/// `space` — transport play/pause, including the streaming hand-off. Kept out
/// of the key match so that dispatch stays a key-to-action table.
fn play_pause_key(app: &mut App, player: &dyn Mpv) {
    if !app.guard_loaded() {
        return;
    }
    let at = app.playhead;
    if app.eof {
        if app.streaming() {
            // A stream ends after its look-ahead window; carry on
            // from the playhead, or restart at 0 at the real end.
            app.stop_stream(player, at, false);
            if at + 0.001 < app.total() {
                app.start_stream();
            } else {
                player.seek_absolute(0.0);
                player.set_pause(false);
            }
        } else {
            // At the end: play restarts from the beginning.
            player.seek_absolute(0.0);
            player.set_pause(false);
        }
    } else if app.streaming() {
        // Pause: the cached EDL takes over at this position.
        app.stop_stream(player, at, false);
    } else if app.paused && app.needs_stream() {
        app.start_stream();
    } else if app.still_on_monitor && !app.needs_stream() {
        // The monitor is a one-frame still and no EDL has landed
        // yet; playing it would just hit its EOF.
        app.set_message("building preview…");
    } else {
        player.toggle_pause();
    }
    // Both directions return to the ambient state; pausing must
    // not blink. Muting still closes the eyes via the action map.
    app.croc.clear();
}

/// Make track `idx` active (clamped) and return its label. Leaves the monitor
/// alone — the pool keeps its asset preview; normal mode reloads on top.
pub(crate) fn select_active_track(app: &mut App, idx: usize) -> Option<String> {
    let n = app.project.timeline.tracks.len();
    if n == 0 {
        return None;
    }
    let track = idx.min(n - 1);
    if app.active_track != track {
        app.active_track = track;
        app.save_session_state();
    }
    Some(track_label(&app.project, app.active_track))
}

/// Make track `idx` active and announce it. The monitor plays the composite
/// of all video tracks, so switching tracks does not reload it.
pub(crate) fn set_active_track(app: &mut App, idx: usize) {
    if let Some(label) = select_active_track(app, idx) {
        app.set_message(&format!("track {label}"));
    }
}
