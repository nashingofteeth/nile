//! The watch/review panel: play a sequence, seek, and record notes as
//! ordinary timeline annotations. The panel never writes cases; the clip
//! expert's `feedback` command consumes the annotations afterwards.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use nle_core::AnnotationKind;
use nle_core::action::Action;
use nle_core::timeline::TrackKind;

use crate::mpv::Mpv;

use super::super::actions::{clip_under, run_action, select_sequence};
use super::super::state::WatchState;
use super::super::{App, Mode};

/// Enter watch mode on the active sequence, paused.
pub(crate) fn open_watch(app: &mut App, player: &dyn Mpv) {
    let active = app.project.active_id();
    let sel = app
        .project
        .sequences
        .iter()
        .position(|sequence| sequence.id == active)
        .unwrap_or(0);
    app.mode = Mode::Watch(WatchState { sel, note: None });
    player.set_pause(true);
    app.set_message("watch — space play · ]/[ sequence · a note · q close");
}

pub(crate) fn watch_key(app: &mut App, player: &dyn Mpv, key: KeyEvent) {
    let (sel, note_open) = match &app.mode {
        Mode::Watch(state) => (state.sel, state.note.is_some()),
        _ => return,
    };
    if note_open {
        note_key(app, player, key);
        return;
    }
    let len = app.project.sequences.len();
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => {
            app.mode = Mode::Normal;
            app.set_message("timeline");
        }
        KeyCode::Char(':') => {
            // The command line is a Normal-mode surface; entering it leaves
            // watch, matching the "drops to Normal" hand-off.
            app.mode = Mode::Command(String::new());
        }
        KeyCode::Char('j') | KeyCode::Down => set_sel(app, sel.saturating_add(1), len),
        KeyCode::Char('k') | KeyCode::Up => set_sel(app, sel.saturating_sub(1), len),
        KeyCode::Char('g') | KeyCode::Home => set_sel(app, 0, len),
        KeyCode::Char('G') | KeyCode::End => set_sel(app, len.saturating_sub(1), len),
        KeyCode::Enter => select_index(app, player, sel, false),
        KeyCode::Char(']') => select_index(app, player, sel.saturating_add(1), true),
        KeyCode::Char('[') => select_index(app, player, sel.saturating_sub(1), true),
        KeyCode::Char(' ') => {
            if app.eof {
                app.playhead = 0.0;
                player.seek_absolute(0.0);
                player.set_pause(false);
            } else {
                player.toggle_pause();
            }
        }
        KeyCode::Char('h') | KeyCode::Left => app.seek_rel(player, -5.0),
        KeyCode::Char('l') | KeyCode::Right => app.seek_rel(player, 5.0),
        KeyCode::Char('a') => {
            player.set_pause(true);
            if let Mode::Watch(state) = &mut app.mode {
                state.note = Some(String::new());
            }
        }
        _ => {}
    }
}

fn set_sel(app: &mut App, sel: usize, len: usize) {
    if let Mode::Watch(state) = &mut app.mode {
        state.sel = sel.min(len.saturating_sub(1));
    }
}

fn select_index(app: &mut App, player: &dyn Mpv, index: usize, autoplay: bool) {
    let Some(sequence) = app.project.sequences.get(index) else {
        return;
    };
    let id = sequence.id;
    set_sel(app, index, app.project.sequences.len());
    if select_sequence(app, player, id).is_none() {
        return;
    }
    if autoplay {
        app.playhead = 0.0;
        player.seek_absolute(0.0);
        player.set_pause(false);
    } else {
        player.set_pause(true);
    }
}

fn note_key(app: &mut App, player: &dyn Mpv, key: KeyEvent) {
    let mut submit = None;
    {
        let Mode::Watch(state) = &mut app.mode else {
            return;
        };
        if key.code == KeyCode::Esc {
            state.note = None;
            return;
        }
        if key.code == KeyCode::Enter {
            submit = state.note.take();
        } else if let Some(text) = state.note.as_mut() {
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
    let Some(text) = submit else {
        return;
    };
    let text = text.trim().to_string();
    if text.is_empty() {
        return;
    }
    let Some(track) = note_track(app) else {
        if let Mode::Watch(state) = &mut app.mode {
            state.note = Some(text);
        }
        app.fail("watch needs a video track for a note");
        return;
    };
    let action = Action::AnnotationAddAt {
        track,
        at: app.playhead,
        to: None,
        kind: AnnotationKind::Note { text: text.clone() },
    };
    if !run_action(app, player, &action)
        && let Mode::Watch(state) = &mut app.mode
    {
        // Keep the text: a failed anchor must not silently discard the note.
        state.note = Some(text);
    }
}

/// The video track a note should anchor to: the active video track with a
/// clip under the playhead, else any such video track, else the first video
/// track. Audio tracks never own a feedback note.
fn note_track(app: &App) -> Option<usize> {
    let tracks = &app.project.timeline.tracks;
    let has_clip = |index: usize| clip_under(&app.project, app.playhead, index).is_some();
    let active = app.active();
    if tracks
        .get(active)
        .is_some_and(|track| track.kind == TrackKind::Video)
        && has_clip(active)
    {
        return Some(active);
    }
    if let Some(index) = tracks
        .iter()
        .enumerate()
        .filter(|(_, track)| track.kind == TrackKind::Video)
        .find(|(index, _)| has_clip(*index))
        .map(|(index, _)| index)
    {
        return Some(index);
    }
    tracks
        .iter()
        .position(|track| track.kind == TrackKind::Video)
}
