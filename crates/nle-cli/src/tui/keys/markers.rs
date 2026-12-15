//! Marker mode: a playhead-following list of the active sequence's markers.
//!
//! The panel owns no cursor. Every timeline navigation key keeps its Normal
//! meaning (cuts, clips, gaps, frames, zoom, playback), so adding a marker
//! never turns `j`/`k` into list movement. Only marker-specific keys are
//! intercepted: `a` compose, Enter jump to the selected marker, `e` retitle
//! it, `x` remove it, `c` resolve it, and `q`/Esc/`m` close.
//!
//! Point markers are sequence-level (`Anchor::Sequence`): they can sit on a
//! gap and survive the clip being deleted. A titled marker is feedback for
//! `clipgen feedback`; a bare marker is a traditional editing marker.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use nle_core::AnnotationKind;
use nle_core::action::Action;

use crate::mpv::Mpv;

use super::super::actions::run_action;
use super::super::motion::half_frame;
use super::super::state::{MarkerComposer, MarkersState};
use super::super::{App, Mode, Pending};
use super::normal_key;

/// Enter marker mode on the active sequence. The monitor keeps its current
/// transport state; the composer pauses when it opens.
pub(crate) fn open_markers(app: &mut App) {
    app.pending = Pending::None;
    app.mode = Mode::Markers(MarkersState {
        sel: None,
        composer: None,
    });
    app.set_message("markers");
}

pub(crate) fn markers_key(app: &mut App, player: &dyn Mpv, key: KeyEvent) {
    if composer_open(app) {
        app.pending = Pending::None;
        composer_key(app, player, key);
        return;
    }
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('m') => {
            app.pending = Pending::None;
            app.mode = Mode::Normal;
            app.set_message("timeline");
        }
        KeyCode::Char('a') => {
            app.pending = Pending::None;
            open_new(app, player);
        }
        KeyCode::Up => {
            app.pending = Pending::None;
            move_selection(app, -1);
        }
        KeyCode::Down => {
            app.pending = Pending::None;
            move_selection(app, 1);
        }
        KeyCode::Enter => {
            app.pending = Pending::None;
            jump_to_selected(app, player);
        }
        KeyCode::Char('e') => {
            app.pending = Pending::None;
            edit_selected(app, player);
        }
        KeyCode::Char('x') | KeyCode::Delete | KeyCode::Backspace => {
            app.pending = Pending::None;
            remove_selected(app, player);
        }
        KeyCode::Char('c') => {
            app.pending = Pending::None;
            resolve_selected(app, player);
        }
        _ => normal_key(app, player, key),
    }
}

fn composer_open(app: &App) -> bool {
    matches!(&app.mode, Mode::Markers(state) if state.composer.is_some())
}

fn open_new(app: &mut App, player: &dyn Mpv) {
    player.set_pause(true);
    if let Mode::Markers(state) = &mut app.mode {
        state.composer = Some(MarkerComposer::New {
            at: app.playhead,
            text: String::new(),
        });
    }
    app.set_message("marker: title");
}

fn edit_selected(app: &mut App, player: &dyn Mpv) {
    let Some((id, text)) = selected_marker(app) else {
        app.set_message("no marker selected");
        return;
    };
    // The composer labels the timestamp frozen; pause before opening it so
    // that is true for an edit as well as a new marker.
    player.set_pause(true);
    if let Mode::Markers(state) = &mut app.mode {
        state.composer = Some(MarkerComposer::Edit { id, text });
    }
    app.set_message("marker: edit title");
}

fn remove_selected(app: &mut App, player: &dyn Mpv) {
    let Some((id, _)) = selected_marker(app) else {
        app.set_message("no marker selected");
        return;
    };
    run_action(app, player, &Action::AnnotationRemove { id });
}

fn resolve_selected(app: &mut App, player: &dyn Mpv) {
    let Some((id, _)) = selected_marker(app) else {
        app.set_message("no marker selected");
        return;
    };
    run_action(app, player, &Action::AnnotationResolve { id });
}

/// The selected marker, or the one under the playhead when nothing is
/// selected.
fn selected_marker(app: &App) -> Option<(u32, String)> {
    let selected = match &app.mode {
        Mode::Markers(state) => state.sel,
        _ => None,
    };
    selected
        .and_then(|id| {
            app.project.annotation(id).and_then(|annotation| {
                matches!(annotation.kind, AnnotationKind::Marker { .. }).then(|| {
                    (
                        annotation.id,
                        annotation.text().unwrap_or_default().to_string(),
                    )
                })
            })
        })
        .or_else(|| marker_at(app))
}

/// Marker ids in timeline order.
fn marker_ids(app: &App) -> Vec<u32> {
    let mut ids: Vec<(f64, u32)> = app
        .project
        .annotations_for(app.project.active_id())
        .filter(|annotation| matches!(annotation.kind, AnnotationKind::Marker { .. }))
        .filter_map(|annotation| {
            app.project
                .annotation_span(annotation)
                .map(|(start, _)| (super::super::motion::secs(&start), annotation.id))
        })
        .collect();
    ids.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    ids.into_iter().map(|(_, id)| id).collect()
}

fn move_selection(app: &mut App, direction: i64) {
    let ids = marker_ids(app);
    if ids.is_empty() {
        app.set_message("no markers on this sequence");
        return;
    }
    let current = selected_marker(app).map(|(id, _)| id);
    let Some(index) = current.and_then(|id| ids.iter().position(|candidate| *candidate == id))
    else {
        // First movement selects the marker at/after the playhead; it does
        // not skip it by applying the direction yet.
        let half = half_frame(&app.project);
        let index = ids
            .iter()
            .position(|id| {
                app.project
                    .annotation(*id)
                    .and_then(|annotation| app.project.annotation_span(annotation))
                    .is_some_and(|(start, _)| {
                        super::super::motion::secs(&start) >= app.playhead - half
                    })
            })
            .unwrap_or(ids.len() - 1);
        if let Mode::Markers(state) = &mut app.mode {
            state.sel = Some(ids[index]);
        }
        return;
    };
    let next = (index as i64 + direction).clamp(0, ids.len() as i64 - 1) as usize;
    if let Mode::Markers(state) = &mut app.mode {
        state.sel = Some(ids[next]);
    }
}

fn jump_to_selected(app: &mut App, player: &dyn Mpv) {
    let Some((id, _)) = selected_marker(app) else {
        app.set_message("no marker selected");
        return;
    };
    let Some((start, _)) = app
        .project
        .annotation(id)
        .and_then(|annotation| app.project.annotation_span(annotation))
    else {
        app.set_message("that marker does not resolve");
        return;
    };
    if let Mode::Markers(state) = &mut app.mode {
        state.sel = Some(id);
    }
    app.seek_to(player, super::super::motion::secs(&start));
    app.set_message("marker");
}

/// The marker whose point sits on the playhead, with its current title.
fn marker_at(app: &App) -> Option<(u32, String)> {
    let half = half_frame(&app.project);
    app.project
        .annotations_for(app.project.active_id())
        .filter(|annotation| matches!(annotation.kind, AnnotationKind::Marker { .. }))
        .filter_map(|annotation| {
            let (start, _) = app.project.annotation_span(annotation)?;
            let start = super::super::motion::secs(&start);
            ((start - app.playhead).abs() <= half).then_some((
                annotation.id,
                annotation.text().unwrap_or_default().to_string(),
            ))
        })
        .min_by_key(|(id, _)| *id)
}

fn composer_key(app: &mut App, player: &dyn Mpv, key: KeyEvent) {
    let mut submit = None;
    {
        let Mode::Markers(state) = &mut app.mode else {
            return;
        };
        let Some(composer) = state.composer.as_mut() else {
            return;
        };
        if key.code == KeyCode::Esc {
            state.composer = None;
            return;
        }
        if key.code == KeyCode::Enter {
            submit = state.composer.take();
        } else {
            let text = match composer {
                MarkerComposer::New { text, .. } | MarkerComposer::Edit { text, .. } => text,
            };
            match key.code {
                KeyCode::Backspace => {
                    text.pop();
                }
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    text.clear();
                }
                KeyCode::Char(character)
                    if !key.modifiers.contains(KeyModifiers::CONTROL)
                        && !key.modifiers.contains(KeyModifiers::ALT) =>
                {
                    text.push(character);
                }
                _ => {}
            }
        }
    }
    let Some(composer) = submit else {
        return;
    };
    let action = match &composer {
        MarkerComposer::New { at, text } => Action::AnnotationAddSequence {
            at: *at,
            kind: AnnotationKind::marker(text),
        },
        MarkerComposer::Edit { id, text } => Action::AnnotationRetitle {
            id: *id,
            text: text.clone(),
        },
    };
    if !run_action(app, player, &action)
        && let Mode::Markers(state) = &mut app.mode
    {
        // Keep the text: a failed add must not silently discard the title.
        state.composer = Some(composer);
    }
}
