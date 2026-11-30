//! The read-only history panel: select a row, refresh the snapshot, close.
//!
//! There is deliberately no jump or undo-on-enter: review never writes.

use crossterm::event::{KeyCode, KeyEvent};

use crate::mpv::Mpv;

use super::super::history::{move_sel, refresh_history, set_sel};
use super::super::{App, Mode};

pub(crate) fn history_key(app: &mut App, _player: &dyn Mpv, key: KeyEvent) {
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => {
            app.mode = Mode::Normal;
            app.set_message("timeline");
        }
        KeyCode::Char('j') | KeyCode::Down => move_sel(app, 1),
        KeyCode::Char('k') | KeyCode::Up => move_sel(app, -1),
        KeyCode::Home | KeyCode::Char('g') => set_sel(app, 0),
        // `set_sel` clamps, so the last row is `len - 1` without reading it.
        KeyCode::End | KeyCode::Char('G') => set_sel(app, usize::MAX),
        KeyCode::Char('r') => match refresh_history(app) {
            Ok(()) => app.set_message("history reloaded"),
            Err(e) => app.fail(&e),
        },
        _ => {}
    }
}
