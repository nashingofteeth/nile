//! The intent-review panel: select, approve/skip/reject as a human, refresh,
//! close. Applying is deliberately not a TUI key; `nile intent apply` owns
//! the project write.

use crossterm::event::{KeyCode, KeyEvent};

use crate::mpv::Mpv;

use super::super::intent::{
    approve_selected, move_sel, refresh_intents, reject_selected, set_sel, skip_selected,
};
use super::super::{App, Mode};

pub(crate) fn intent_key(app: &mut App, _player: &dyn Mpv, key: KeyEvent) {
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => {
            app.mode = Mode::Normal;
            app.set_message("timeline");
        }
        KeyCode::Char('j') | KeyCode::Down => move_sel(app, 1),
        KeyCode::Char('k') | KeyCode::Up => move_sel(app, -1),
        KeyCode::Home | KeyCode::Char('g') => set_sel(app, 0),
        KeyCode::End | KeyCode::Char('G') => set_sel(app, usize::MAX),
        KeyCode::Char('a') => approve_selected(app),
        KeyCode::Char('s') => skip_selected(app),
        KeyCode::Char('x') | KeyCode::Char('D') => reject_selected(app),
        KeyCode::Char('r') => match refresh_intents(app) {
            Ok(()) => app.set_message("intents reloaded"),
            Err(e) => app.fail(&e),
        },
        _ => {}
    }
}
