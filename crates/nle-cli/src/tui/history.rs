//! The read-only history panel: a snapshot of one sequence's undo/redo log.
//!
//! Opening and `r` take a fresh `History::log()`; the panel never edits or
//! replays an entry. A remote session has no local stacks, so it says so
//! instead of showing an empty log.

use super::state::HistoryState;
use super::{App, Mode};

/// Open the panel on the active sequence's log.
pub(crate) fn open_history(app: &mut App) {
    let sequence = app.project.active_id();
    let Some(history) = app.project.history() else {
        app.fail("history needs a direct session — stop `nile serve` or `nile mcp`");
        return;
    };
    let entries = history.log();
    let n = entries.len();
    app.mode = Mode::History(HistoryState {
        sequence,
        entries,
        sel: 0,
    });
    // The keys live in `hints_for`; the message reports the list.
    app.set_message(&format!("history: {n} entries"));
}

/// Re-snapshot the active sequence's stack (`r`). Keeps the cursor, clamped.
pub(crate) fn refresh_history(app: &mut App) -> Result<(), String> {
    let sequence = app.project.active_id();
    let entries = app
        .project
        .history()
        .ok_or_else(|| "history needs a direct session".to_string())?
        .log();
    if let Mode::History(state) = &mut app.mode {
        state.sequence = sequence;
        state.entries = entries;
        state.sel = state.sel.min(state.entries.len().saturating_sub(1));
    }
    Ok(())
}

/// The selected entry, clamped to the snapshot.
pub(crate) fn history_sel(app: &App) -> Option<usize> {
    match &app.mode {
        Mode::History(state) => Some(state.sel.min(state.entries.len().saturating_sub(1))),
        _ => None,
    }
}

pub(crate) fn move_sel(app: &mut App, delta: isize) {
    let Some(sel) = history_sel(app) else { return };
    let len = match &app.mode {
        Mode::History(state) => state.entries.len(),
        _ => return,
    };
    let next = (sel as isize + delta).clamp(0, len.saturating_sub(1) as isize) as usize;
    set_sel(app, next);
}

pub(crate) fn set_sel(app: &mut App, sel: usize) {
    if let Mode::History(state) = &mut app.mode {
        state.sel = sel.min(state.entries.len().saturating_sub(1));
    }
}
