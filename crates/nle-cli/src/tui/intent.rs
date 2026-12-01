//! The intent-review panel: list stored proposals, read the selected brief,
//! and approve/skip/reject as a human.
//!
//! Applying stays a CLI/server action (`nile intent apply`); the panel never
//! writes the project, so a review cannot change the timeline by accident.

use nle_core::Actor;

use super::state::IntentsState;
use super::{App, Mode};

/// Open the panel and load the store once.
pub(crate) fn open_intents(app: &mut App) {
    app.mode = Mode::Intents(IntentsState {
        items: Vec::new(),
        sel: 0,
    });
    match refresh_intents(app) {
        Ok(()) => {
            let n = count(app);
            app.set_message(&format!("intents: {n}"));
        }
        Err(e) => app.fail(&e),
    }
}

/// Re-read the store and keep the cursor, clamped. A refused store is a
/// message, never a silent empty list.
pub(crate) fn refresh_intents(app: &mut App) -> Result<(), String> {
    let items = app
        .project
        .list_intents(None)
        .map_err(|error| error.to_string())?;
    if let Mode::Intents(state) = &mut app.mode {
        state.items = items;
        state.sel = state.sel.min(state.items.len().saturating_sub(1));
    }
    Ok(())
}

fn count(app: &App) -> usize {
    match &app.mode {
        Mode::Intents(state) => state.items.len(),
        _ => 0,
    }
}

/// The selected row, clamped to the current list.
pub(crate) fn intents_sel(app: &App) -> Option<usize> {
    match &app.mode {
        Mode::Intents(state) => Some(state.sel.min(state.items.len().saturating_sub(1))),
        _ => None,
    }
}

pub(crate) fn move_sel(app: &mut App, delta: isize) {
    let Some(sel) = intents_sel(app) else { return };
    let len = match &app.mode {
        Mode::Intents(state) => state.items.len(),
        _ => return,
    };
    let next = (sel as isize + delta).clamp(0, len.saturating_sub(1) as isize) as usize;
    set_sel(app, next);
}

pub(crate) fn set_sel(app: &mut App, sel: usize) {
    if let Mode::Intents(state) = &mut app.mode {
        state.sel = sel.min(state.items.len().saturating_sub(1));
    }
}

/// The selected summary's id, if the list has one.
pub(crate) fn selected_id(app: &App) -> Option<u64> {
    let sel = intents_sel(app)?;
    match &app.mode {
        Mode::Intents(state) => state.items.get(sel).map(|intent| intent.id),
        _ => None,
    }
}

pub(crate) fn approve_selected(app: &mut App) {
    let Some(id) = selected_id(app) else {
        app.set_message("no intents");
        return;
    };
    match app.project.approve_intent(id, Actor::Human) {
        Ok(_) => {
            let _ = refresh_intents(app);
            app.set_message(&format!("intent #{id} approved by human"));
        }
        Err(error) => app.fail(&error.to_string()),
    }
}

pub(crate) fn skip_selected(app: &mut App) {
    let Some(id) = selected_id(app) else {
        app.set_message("no intents");
        return;
    };
    match app
        .project
        .skip_intent(id, Actor::Human, None, "skipped in the TUI")
    {
        Ok(_) => {
            let _ = refresh_intents(app);
            app.set_message(&format!("intent #{id} skipped by human"));
        }
        Err(error) => app.fail(&error.to_string()),
    }
}

pub(crate) fn reject_selected(app: &mut App) {
    let Some(id) = selected_id(app) else {
        app.set_message("no intents");
        return;
    };
    match app
        .project
        .reject_intent(id, Actor::Human, "rejected in the TUI")
    {
        Ok(_) => {
            let _ = refresh_intents(app);
            app.set_message(&format!("intent #{id} rejected"));
        }
        Err(error) => app.fail(&error.to_string()),
    }
}
