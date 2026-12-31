//! The settings panel's key handler: move, cycle/edit a setting, close.

use crossterm::event::{KeyCode, KeyEvent};

use nle_core::{AudioSource, ExportPreset, Fit};

use crate::mpv::Mpv;

use super::super::actions::{persist_and_refresh, refresh_after_persist};
use super::super::settings::{SettingField, close_settings, move_sel, selected, set_sel};
use super::super::{App, Mode};

pub(crate) fn settings_key(app: &mut App, player: &dyn Mpv, key: KeyEvent) {
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('S') => close_settings(app),
        KeyCode::Char('j') | KeyCode::Down => move_sel(app, 1),
        KeyCode::Char('k') | KeyCode::Up => move_sel(app, -1),
        KeyCode::Home | KeyCode::Char('g') => set_sel(app, 0),
        KeyCode::End | KeyCode::Char('G') => set_sel(app, usize::MAX),
        KeyCode::Enter | KeyCode::Char(' ') => apply_selected(app, player),
        _ => {}
    }
}

fn apply_selected(app: &mut App, player: &dyn Mpv) {
    let Some(field) = selected(app) else {
        return;
    };
    let id = app.project.active_id();
    match field {
        SettingField::Fit => {
            let current = app.project.fit;
            let next = next_in(&Fit::ALL, current);
            let result = app.project.set_fit(id, next);
            finish_setting(app, player, result);
        }
        SettingField::ExportPreset => {
            let next = match app.project.export_preset {
                ExportPreset::Preview => ExportPreset::Balanced,
                ExportPreset::Balanced => ExportPreset::Max,
                ExportPreset::Max => ExportPreset::Preview,
            };
            let result = app.project.set_export_preset(id, next);
            finish_setting(app, player, result);
        }
        SettingField::AudioSource => {
            let current = app.project.audio_source;
            let next = next_in(&AudioSource::ALL, current);
            let result = app.project.set_audio_source(id, next);
            finish_setting(app, player, result);
        }
        SettingField::Normalize => {
            let mut audio = app.project.audio;
            audio.normalize = !audio.normalize;
            app.playhead = app.project.set_playhead(app.playhead);
            match app.project.set_audio(audio) {
                Ok(desc) => {
                    app.note_project();
                    app.note_history();
                    refresh_after_persist(app, player);
                    app.set_message(&desc);
                }
                Err(e) => {
                    app.note_if_current();
                    app.set_message(&format!("audio failed: {e}"));
                }
            }
        }
        SettingField::FadeIn => prefill(app, "sequence audio --fade-in ", "fade in"),
        SettingField::FadeOut => prefill(app, "sequence audio --fade-out ", "fade out"),
        SettingField::Fps | SettingField::Canvas | SettingField::Project => {
            app.set_message("read-only — fps and canvas are set when the sequence is created");
        }
    }
}

fn next_in<T: Copy + PartialEq>(all: &[T], current: T) -> T {
    let index = all.iter().position(|item| *item == current).unwrap_or(0);
    all[(index + 1) % all.len()]
}

fn finish_setting(
    app: &mut App,
    player: &dyn Mpv,
    result: Result<String, crate::session::SessionError>,
) {
    match result {
        Ok(desc) => {
            if persist_and_refresh(app, player) {
                app.set_message(&desc);
            }
        }
        Err(e) => app.set_message(&format!("settings failed: {e}")),
    }
}

fn prefill(app: &mut App, command: &str, what: &str) {
    app.mode = Mode::Command(command.to_string());
    app.set_message(&format!("complete {what}, then enter"));
}
