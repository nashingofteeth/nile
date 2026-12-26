//! Text-based editing over a loaded transcript: word selection, cut/keep and
//! seek to the mapped timeline start. The core planner owns the mapping; this
//! mode only turns keys into selections and one catalog action batch.

use crossterm::event::{KeyCode, KeyEvent};

use nle_core::format_seconds;
use nle_core::secs_f64;
use nle_core::transcript_edit::{
    TranscriptEditMode, map_transcript_selection, plan_transcript_edit,
};

use crate::mpv::Mpv;

use super::super::actions::run_actions;
use super::super::{App, Mode};

pub(crate) fn transcript_key(app: &mut App, player: &dyn Mpv, key: KeyEvent) {
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => {
            app.mode = Mode::Normal;
            app.set_message("timeline");
        }
        KeyCode::Char('j') | KeyCode::Down => move_cursor(app, 1),
        KeyCode::Char('k') | KeyCode::Up => move_cursor(app, -1),
        KeyCode::Char('g') | KeyCode::Home => set_cursor(app, 0),
        KeyCode::Char('G') | KeyCode::End => {
            let last = match &app.mode {
                Mode::Transcript(state) => state.transcript.words.len().saturating_sub(1),
                _ => 0,
            };
            set_cursor(app, last);
        }
        KeyCode::Char('v') => toggle_anchor(app),
        KeyCode::Char('d') => edit_selection(app, player, TranscriptEditMode::Cut),
        KeyCode::Char('K') => edit_selection(app, player, TranscriptEditMode::Keep),
        KeyCode::Enter => seek_to_selection(app, player),
        _ => {}
    }
}

fn move_cursor(app: &mut App, delta: i64) {
    let Some((cursor, len)) = cursor_len(app) else {
        return;
    };
    if len == 0 {
        return;
    }
    let next = (cursor as i64 + delta).clamp(0, len as i64 - 1) as usize;
    set_cursor(app, next);
}

fn cursor_len(app: &App) -> Option<(usize, usize)> {
    match &app.mode {
        Mode::Transcript(state) => Some((state.cursor, state.transcript.words.len())),
        _ => None,
    }
}

fn set_cursor(app: &mut App, cursor: usize) {
    let word = match &mut app.mode {
        Mode::Transcript(state) => {
            if state.transcript.words.is_empty() {
                return;
            }
            let last = state.transcript.words.len().saturating_sub(1);
            state.cursor = cursor.min(last);
            let word = &state.transcript.words[state.cursor];
            (
                state.cursor + 1,
                state.transcript.words.len(),
                word.text.clone(),
            )
        }
        _ => return,
    };
    app.set_message(&format!("word {}/{}: {}", word.0, word.1, word.2));
}

fn toggle_anchor(app: &mut App) {
    let anchored = match &mut app.mode {
        Mode::Transcript(state) => {
            if state.transcript.words.is_empty() {
                app.set_message("transcript has no words");
                return;
            }
            if state.anchor.is_some() {
                state.anchor = None;
                None
            } else {
                state.anchor = Some(state.cursor);
                Some(state.cursor + 1)
            }
        }
        _ => return,
    };
    match anchored {
        Some(label) => app.set_message(&format!("selection anchored at word {label}")),
        None => app.set_message("selection cleared — editing the cursor word"),
    }
}

fn edit_selection(app: &mut App, player: &dyn Mpv, mode: TranscriptEditMode) {
    let Some((hash, transcript, track, selection)) = state_parts(app) else {
        return;
    };
    let plan = match plan_transcript_edit(&app.project, track, &transcript, selection, mode) {
        Ok(plan) => plan,
        Err(error) => {
            app.fail(&format!("transcript {hash}: {}", error.user_message()));
            return;
        }
    };
    let labels = format!(
        "{} words {}..={}",
        mode.label(),
        selection.first() + 1,
        selection.last() + 1
    );
    if plan.actions.is_empty() {
        app.set_message(&format!("{labels} on track {} — nothing to cut", track + 1));
        clear_anchor(app);
        return;
    }
    let detail = format!(
        "{labels} → {} (track {})",
        ranges_label(&plan.removed),
        track + 1
    );
    if run_actions(app, player, &plan.actions, Some(secs_f64(&plan.focus))) {
        clear_anchor(app);
        app.set_message(&detail);
    }
}

fn seek_to_selection(app: &mut App, player: &dyn Mpv) {
    let Some((hash, transcript, track, selection)) = state_parts(app) else {
        return;
    };
    let ranges = match map_transcript_selection(&app.project, track, &transcript, selection) {
        Ok(ranges) => ranges,
        Err(error) => {
            app.fail(&format!("transcript {hash}: {}", error.user_message()));
            return;
        }
    };
    let Some(first) = ranges.first() else {
        return;
    };
    let at = secs_f64(&first.start);
    app.seek_to(player, at);
    let clock = super::super::motion::fmt_timecode(app.playhead, app.project.fps.as_ref());
    app.set_message(&format!(
        "transcript → {} (mapped word {}..={} at {})",
        clock,
        selection.first() + 1,
        selection.last() + 1,
        format_seconds(&first.start)
    ));
}

fn state_parts(
    app: &App,
) -> Option<(
    String,
    nle_core::Transcript,
    usize,
    nle_core::transcript_edit::WordSelection,
)> {
    match &app.mode {
        Mode::Transcript(state) => Some((
            state.hash.clone(),
            state.transcript.clone(),
            state.track,
            state.word_selection(),
        )),
        _ => None,
    }
}

fn clear_anchor(app: &mut App) {
    if let Mode::Transcript(state) = &mut app.mode {
        state.anchor = None;
    }
}

fn ranges_label(ranges: &[nle_core::transcript_edit::MappedRange]) -> String {
    ranges
        .iter()
        .map(|range| {
            format!(
                "{}..{}",
                format_seconds(&range.start),
                format_seconds(&range.end)
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}
