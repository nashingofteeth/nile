//! The intent-review panel: select, inspect preview/evidence, accept/apply,
//! approve/skip/reject/note as a human, cycle base alternates, refresh and
//! close.

use crossterm::event::{KeyCode, KeyEvent};

use nle_core::MAX_REVIEW_NOTE_BYTES;

use crate::mpv::Mpv;

use super::super::intent::{
    accept_selected, approve_selected, cancel_composer, commit_composer, move_sel, open_composer,
    refresh_intents, set_sel, skip_selected, toggle_alternate,
};
use super::super::state::IntentComposerKind;
use super::super::{App, Mode};

pub(crate) fn intent_key(app: &mut App, player: &dyn Mpv, key: KeyEvent) {
    if composer_open(app) {
        composer_key(app, key);
        return;
    }
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => {
            app.mode = Mode::Normal;
            app.set_message("timeline");
        }
        KeyCode::Char('j') | KeyCode::Down => move_sel(app, 1),
        KeyCode::Char('k') | KeyCode::Up => move_sel(app, -1),
        KeyCode::Home | KeyCode::Char('g') => set_sel(app, 0),
        KeyCode::End | KeyCode::Char('G') => set_sel(app, usize::MAX),
        KeyCode::Tab => toggle_alternate(app, 1),
        KeyCode::BackTab => toggle_alternate(app, -1),
        KeyCode::Enter => {
            accept_selected(app, player);
        }
        KeyCode::Char('a') => approve_selected(app),
        KeyCode::Char('s') => skip_selected(app),
        KeyCode::Char('x') | KeyCode::Char('D') => open_composer(app, IntentComposerKind::Reject),
        KeyCode::Char('n') => open_composer(app, IntentComposerKind::Note),
        KeyCode::Char('r') => match refresh_intents(app) {
            Ok(()) => app.set_message("intents reloaded"),
            Err(e) => app.fail(&e),
        },
        _ => {}
    }
}

fn composer_open(app: &App) -> bool {
    matches!(&app.mode, Mode::Intents(state) if state.composer.is_some())
}

fn composer_key(app: &mut App, key: KeyEvent) {
    match key.code {
        KeyCode::Esc => cancel_composer(app),
        KeyCode::Enter => commit_composer(app),
        KeyCode::Backspace => {
            if let Mode::Intents(state) = &mut app.mode
                && let Some(composer) = &mut state.composer
            {
                composer.text.pop();
            }
        }
        KeyCode::Char(c) => {
            if let Mode::Intents(state) = &mut app.mode
                && let Some(composer) = &mut state.composer
                && composer.text.len() + c.len_utf8() <= MAX_REVIEW_NOTE_BYTES
            {
                composer.text.push(c);
            }
        }
        _ => {}
    }
}
