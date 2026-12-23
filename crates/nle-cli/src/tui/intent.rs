//! The intent-review panel: list stored proposals, inspect the selected
//! proposal's preview/evidence, accept as one undoable edit, reject/note, and
//! compare proposals built on the same base.
//!
//! Preview and note/reject writes refresh from the store so the panel cannot
//! drift from the project or its CAS baseline.

use nle_core::{Actor, IntentState};

use super::persist::adopt_remote_change;
use super::state::{IntentComposer, IntentComposerKind, IntentReview, IntentsState};
use super::{App, Mode};

pub(crate) fn is_reviewable(state: IntentState) -> bool {
    matches!(state, IntentState::Proposed | IntentState::Approved)
}

/// Open the panel and load the store plus the selected proposal's preview.
pub(crate) fn open_intents(app: &mut App) {
    app.mode = Mode::Intents(IntentsState::default());
    match refresh_intents(app) {
        Ok(()) => {
            let n = count(app);
            app.set_message(&format!("intents: {n}"));
        }
        Err(e) => app.fail(&e),
    }
}

/// Re-read the store, keep the cursor clamped, and reload the selected preview.
pub(crate) fn refresh_intents(app: &mut App) -> Result<(), String> {
    let items = app
        .project
        .list_intents(None)
        .map_err(|error| error.to_string())?;
    if let Mode::Intents(state) = &mut app.mode {
        state.items = items;
        state.sel = state.sel.min(state.items.len().saturating_sub(1));
    }
    refresh_review(app);
    Ok(())
}

/// Recompute the selected proposal's preview/evidence. A stale or refused
/// preview is panel state, never a fatal error.
pub(crate) fn refresh_review(app: &mut App) {
    let id = match &app.mode {
        Mode::Intents(state) => state
            .items
            .get(state.sel)
            .filter(|intent| is_reviewable(intent.state))
            .map(|intent| intent.id),
        _ => None,
    };
    let review = match id {
        None => IntentReview::None,
        Some(id) => match app.project.preview_intent(id) {
            Ok(preview) => IntentReview::Ready(Box::new(preview)),
            Err(error) => IntentReview::Refused(clean_error(&error)),
        },
    };
    if let Mode::Intents(state) = &mut app.mode {
        state.review = review;
    }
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
    refresh_review(app);
}

/// The selected summary's id, if the list has one.
pub(crate) fn selected_id(app: &App) -> Option<u64> {
    let sel = intents_sel(app)?;
    match &app.mode {
        Mode::Intents(state) => state.items.get(sel).map(|intent| intent.id),
        _ => None,
    }
}

fn selected_summary(app: &App) -> Option<nle_protocol::IntentSummary> {
    let sel = intents_sel(app)?;
    match &app.mode {
        Mode::Intents(state) => state.items.get(sel).cloned(),
        _ => None,
    }
}

/// Cycle through reviewable proposals sharing the selected proposal's base
/// revision, so two proposals from one baseline can be compared.
pub(crate) fn toggle_alternate(app: &mut App, direction: i32) {
    let Some(summary) = selected_summary(app) else {
        app.set_message("no intents");
        return;
    };
    let Some(state) = (match &app.mode {
        Mode::Intents(state) => Some(state),
        _ => None,
    }) else {
        return;
    };
    let group: Vec<usize> = state
        .items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            item.base_revision == summary.base_revision && is_reviewable(item.state)
        })
        .map(|(index, _)| index)
        .collect();
    if group.len() <= 1 {
        app.set_message(&format!("no alternates on base r{}", summary.base_revision));
        return;
    }
    let next = match group.iter().position(|index| {
        state
            .items
            .get(*index)
            .is_some_and(|item| item.id == summary.id)
    }) {
        Some(position) => {
            let offset = position as i32 + direction;
            offset.rem_euclid(group.len() as i32) as usize
        }
        None if direction >= 0 => 0,
        None => group.len() - 1,
    };
    let index = group[next];
    let id = state.items[index].id;
    set_sel(app, index);
    app.set_message(&format!(
        "alternate #{id} on base r{}",
        summary.base_revision
    ));
}

/// Accept the selected proposal: apply it through the shared CAS/one-undo path
/// and refresh the TUI project, monitor/caches and intents list.
pub(crate) fn accept_selected(app: &mut App, _player: &dyn crate::mpv::Mpv) -> bool {
    let Some(id) = selected_id(app) else {
        app.set_message("no intents");
        return false;
    };
    let before_active = app.project.active_id();
    let revision = app.project.revision();
    match app.project.apply_intent(id, revision) {
        Ok(applied) => {
            if !app.project.is_remote() {
                app.note_project();
                app.note_history();
                app.note_register();
            }
            if app.project.active_id() != before_active {
                app.active_track = 0;
            }
            adopt_remote_change(app);
            let mut message = if applied.outcome.changed {
                format!("✓ intent #{id} applied — {}", applied.outcome.desc)
            } else {
                format!("✓ intent #{id} applied — no project change")
            };
            if !applied.warnings.is_empty() {
                message.push_str(&format!(" — {}", applied.warnings.join("; ")));
            }
            if let Err(error) = refresh_intents(app) {
                app.fail(&error);
                return true;
            }
            advance_past_decided(app);
            app.set_message(&message);
            true
        }
        Err(error) => {
            app.fail(&intent_error(id, &error));
            refresh_review(app);
            false
        }
    }
}

fn advance_past_decided(app: &mut App) {
    let next = match &app.mode {
        Mode::Intents(state)
            if state
                .items
                .get(state.sel)
                .is_some_and(|intent| !is_reviewable(intent.state)) =>
        {
            let len = state.items.len();
            (state.sel..len)
                .chain(0..state.sel)
                .find(|index| is_reviewable(state.items[*index].state))
        }
        _ => None,
    };
    let Some(next) = next else { return };
    if let Mode::Intents(state) = &mut app.mode {
        state.sel = next;
    }
    refresh_review(app);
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

/// Open the composer for `kind`, prefilled with the selected proposal's note.
pub(crate) fn open_composer(app: &mut App, kind: IntentComposerKind) {
    let Some(summary) = selected_summary(app) else {
        app.set_message("no intents");
        return;
    };
    let allowed = match kind {
        IntentComposerKind::Note => !matches!(summary.state, IntentState::Applied),
        IntentComposerKind::Reject => is_reviewable(summary.state),
    };
    if !allowed {
        app.fail(&format!(
            "intent #{} is {} — not reviewable",
            summary.id,
            state_label(summary.state)
        ));
        return;
    }
    let text = summary.review_note.clone();
    if let Mode::Intents(state) = &mut app.mode {
        state.composer = Some(IntentComposer {
            id: summary.id,
            kind,
            text,
        });
    }
    app.set_message(&format!(
        "intent #{} {}: type · enter save · esc cancel",
        summary.id,
        kind.label()
    ));
}

/// Commit the open composer. An error keeps the composer open so the text is
/// not lost.
pub(crate) fn commit_composer(app: &mut App) {
    let Some(composer) = (match &mut app.mode {
        Mode::Intents(state) => state.composer.take(),
        _ => None,
    }) else {
        return;
    };
    let id = composer.id;
    let text_trimmed = composer.text.trim();
    let result = match composer.kind {
        IntentComposerKind::Note => app
            .project
            .annotate_intent(id, Actor::Human, text_trimmed)
            .map(|_| ()),
        IntentComposerKind::Reject => app
            .project
            .reject_intent(id, Actor::Human, text_trimmed)
            .map(|_| ()),
    };
    match result {
        Ok(()) => {
            let message = match composer.kind {
                IntentComposerKind::Note if text_trimmed.is_empty() => {
                    format!("intent #{id} note cleared")
                }
                IntentComposerKind::Note => format!("intent #{id} note saved"),
                IntentComposerKind::Reject => format!("intent #{id} rejected"),
            };
            if let Err(error) = refresh_intents(app) {
                app.fail(&error);
                return;
            }
            app.set_message(&message);
        }
        Err(error) => {
            if let Mode::Intents(state) = &mut app.mode {
                state.composer = Some(composer);
            }
            app.fail(&intent_error(id, &error));
        }
    }
}

pub(crate) fn cancel_composer(app: &mut App) {
    if let Mode::Intents(state) = &mut app.mode {
        state.composer = None;
    }
    app.set_message("intents");
}

/// Render a session error without the remote protocol prefix, naming the
/// intent once.
fn intent_error(id: u64, error: &crate::session::SessionError) -> String {
    let text = clean_error(error);
    if text.starts_with(&format!("intent #{id}:")) {
        text
    } else {
        format!("intent #{id}: {text}")
    }
}

fn clean_error(error: &crate::session::SessionError) -> String {
    let text = error.to_string();
    text.strip_prefix("protocol: ").unwrap_or(&text).to_string()
}

fn state_label(state: IntentState) -> &'static str {
    match state {
        IntentState::Draft => "draft",
        IntentState::Proposed => "proposed",
        IntentState::Approved => "approved",
        IntentState::Applied => "applied",
        IntentState::Rejected => "rejected",
        IntentState::Superseded => "superseded",
    }
}
