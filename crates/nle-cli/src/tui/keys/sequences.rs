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
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => close(app),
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

fn close(app: &mut App) {
    app.mode = Mode::Normal;
    app.set_message("timeline");
}

/// Switch to the selected sequence, then close. The active row just closes:
/// re-selecting it would flush and reload the monitor for no change.
fn switch_selected(app: &mut App, player: &dyn Mpv) {
    let Some(id) = selected_id(app) else {
        close(app);
        return;
    };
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
