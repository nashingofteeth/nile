//! The sequence switcher: move, switch, prefill a write, refresh, close.
//!
//! Enter switches through the shared `select_sequence` (persists `active`,
//! flushes playheads, reloads the monitor). `a`/`D`/`R` only prefill the
//! command line — the panel never writes the project itself.

use crossterm::event::{KeyCode, KeyEvent};

use crate::mpv::Mpv;

use super::super::actions::select_sequence;
use super::super::sequences::{move_sel, refresh_sequences, selected_id, set_sel};
use super::super::{App, Mode};

pub(crate) fn sequences_key(app: &mut App, player: &dyn Mpv, key: KeyEvent) {
    // `/` search mode owns most keys (including j/k and digits) until Enter or
    // Esc; only movement by arrow keys stays available.
    if matches!(&app.mode, Mode::Sequences(state) if state.query.is_some()) {
        match key.code {
            KeyCode::Esc => clear_search(app),
            KeyCode::Enter => switch_selected(app, player),
            KeyCode::Backspace => {
                if let Mode::Sequences(state) = &mut app.mode
                    && let Some(query) = &mut state.query
                {
                    query.pop();
                    state.sel = 0;
                }
            }
            KeyCode::Up => move_sel(app, -1),
            KeyCode::Down => move_sel(app, 1),
            KeyCode::Char(c) => {
                if let Mode::Sequences(state) = &mut app.mode
                    && let Some(query) = &mut state.query
                {
                    query.push(c);
                    state.sel = 0;
                }
            }
            _ => {}
        }
        return;
    }

    // Digits build a chord: `<N> enter` switches to sequence id N.
    if let KeyCode::Char(c @ '0'..='9') = key.code {
        let n = if let Mode::Sequences(state) = &mut app.mode {
            let next = state
                .goto
                .unwrap_or(0)
                .saturating_mul(10)
                .saturating_add(c.to_digit(10).unwrap_or(0));
            state.goto = Some(next);
            next
        } else {
            0
        };
        app.set_message(&format!("go to sequence #{n} — enter"));
        return;
    }
    if key.code == KeyCode::Enter {
        let goto = match &mut app.mode {
            Mode::Sequences(state) => state.goto.take(),
            _ => None,
        };
        match goto {
            Some(id) => switch_to_id(app, player, id),
            None => switch_selected(app, player),
        }
        return;
    }
    // Any other key cancels a pending number (and its notice).
    let cancelled = if let Mode::Sequences(state) = &mut app.mode {
        state.goto.take().is_some()
    } else {
        false
    };
    if cancelled {
        app.set_message("sequences");
    }

    match key.code {
        KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('s') => close(app),
        KeyCode::Char('/') => {
            if let Mode::Sequences(state) = &mut app.mode {
                state.query = Some(String::new());
            }
            app.set_message("search sequences — type name or id, enter to switch");
        }
        KeyCode::Char('j') | KeyCode::Down => move_sel(app, 1),
        KeyCode::Char('k') | KeyCode::Up => move_sel(app, -1),
        // `g` and `G` reach the ends; a second `g` is the vim `gg` habit and
        // lands in the same place.
        KeyCode::Home | KeyCode::Char('g') => set_sel(app, 0),
        KeyCode::End | KeyCode::Char('G') => set_sel(app, usize::MAX),
        KeyCode::Enter | KeyCode::Char('l') | KeyCode::Char('o') => switch_selected(app, player),
        KeyCode::Char('a') => prefill(app, "sequence add ".to_string(), "sequence add"),
        KeyCode::Char('D') => {
            let Some(id) = selected_id(app) else { return };
            prefill(
                app,
                format!("sequence derive --from {id} --name "),
                "sequence derive",
            );
        }
        KeyCode::Char('R') => {
            let Some(id) = selected_id(app) else { return };
            prefill(
                app,
                format!("sequence regenerate {id}"),
                "sequence regenerate",
            );
        }
        KeyCode::Char('r') => {
            refresh_sequences(app);
            app.set_message("sequences reloaded");
        }
        _ => {}
    }
}

/// Leave search mode and restore the cursor to the row it was on if it still
/// exists (otherwise the first row).
fn clear_search(app: &mut App) {
    let selected = selected_id(app);
    if let Mode::Sequences(state) = &mut app.mode {
        state.query = None;
        let len = state.rows.len();
        state.sel = selected
            .and_then(|id| state.rows.iter().position(|row| row.id == id))
            .unwrap_or(0)
            .min(len.saturating_sub(1));
    }
    app.set_message("sequences");
}

fn close(app: &mut App) {
    app.mode = Mode::Normal;
    app.set_message("timeline");
}

/// Switch to the selected sequence, then close. The active row just closes:
/// re-selecting it would flush and reload the monitor for no change.
fn switch_selected(app: &mut App, player: &dyn Mpv) {
    let Some(id) = selected_id(app) else {
        if matches!(&app.mode, Mode::Sequences(state) if state.query.is_some()) {
            app.set_message("no sequence matches the search");
        } else {
            close(app);
        }
        return;
    };
    switch_to_id(app, player, id);
}

/// Switch by sequence id (the selected row or a numeric chord).
fn switch_to_id(app: &mut App, player: &dyn Mpv, id: u32) {
    if app.project.sequence(id).is_none() {
        app.set_message(&format!("no sequence #{id}"));
        return;
    }
    if id == app.project.active_id() {
        close(app);
        return;
    }
    if select_sequence(app, player, id).is_some() {
        app.mode = Mode::Normal;
    }
}

/// Hand the write back to the command line: the panel deliberately runs
/// nothing that changes the project.
fn prefill(app: &mut App, command: String, what: &str) {
    app.mode = Mode::Command(command);
    app.set_message(&format!("complete {what}, then enter"));
}
