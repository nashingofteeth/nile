//! `:sequence` — list, switch, add, derive, regenerate, audio and
//! export-preset settings.
use nle_core::action;

use crate::cmd::export::QualityPreset;
use crate::mpv::Mpv;

use super::super::super::App;
use super::super::super::actions::{persist_and_refresh, persist_with_ui, select_sequence};
use super::super::super::sequences::{open_sequences, sequence_line};
use super::super::pool::leave_pool_command;

/// `:sequence [ls|N|use N|add NAME [--width W --height H|--canvas P] [--fps RATE]
/// [--preset T]|derive --from N --name NAME [--size WxH|--canvas P] [--fps RATE]
/// [--preset T]|regenerate ID [--force] [--preset T|--inherit]|preset ID
/// [TIER|--inherit]]` — list, switch, add, snapshot-copy, refresh from a
/// changed source or configure sequences.
/// Switching is session state: it saves the project (active + playhead),
/// switches undo, and reloads the monitor.
fn audio_failed(app: &mut App, error: crate::session::SessionError) -> String {
    app.note_if_current();
    format!("audio failed: {error}")
}

pub(crate) fn sequence_command(
    app: &mut App,
    player: &dyn Mpv,
    f: &mut action::Flags,
) -> Option<String> {
    const USAGE: &str = "usage: :sequence [ls|N|use N|add NAME [--width W --height H|--canvas P] [--fit F] [--fps RATE] [--preset T]|derive --from N --name NAME [--size WxH|--canvas P] [--fit F] [--fps RATE] [--preset T]|regenerate ID [--force] [--preset T|--inherit]|fit ID FIT|audio-source ID mix|tracks|preset ID [TIER|--inherit]|audio [--normalize [BOOL] --fade-in S --fade-out S]]";
    const AUDIO_USAGE: &str =
        "usage: :sequence audio [--normalize [BOOL]] [--fade-in S] [--fade-out S]";
    let parse_preset = |f: &mut action::Flags| -> Result<Option<nle_core::ExportPreset>, String> {
        let Some(value) = f.take("preset") else {
            return Ok(None);
        };
        QualityPreset::parse(&value)
            .map(|preset| Some(preset.into()))
            .ok_or_else(|| format!("--preset expects preview|balanced|max, got {value:?}"))
    };
    let verb = f.positional();
    match verb.as_deref() {
        // Bare `:sequence` (and `:seq`) opens the snapshot switcher; `ls`
        // keeps the one-line printed list for scripts and small terminals.
        None => {
            if let Err(e) = f.finish(USAGE) {
                return Some(e.to_string());
            }
            leave_pool_command(app, player);
            open_sequences(app);
            None
        }
        Some("ls") => {
            if let Err(e) = f.finish(USAGE) {
                return Some(e.to_string());
            }
            let active = app.project.active_id();
            let lines: Vec<String> = app
                .project
                .sequences_by_name()
                .into_iter()
                .map(|sequence| sequence_line(sequence, active))
                .collect();
            for line in &lines {
                crate::log::line(line);
            }
            Some(format!(
                "{} sequence(s) · {}",
                lines.len(),
                lines.join(" · ")
            ))
        }
        Some("use") => {
            let Some(id) = f.positional() else {
                return Some(USAGE.to_string());
            };
            let id = match id.parse::<u32>() {
                Ok(id) => id,
                Err(_) => return Some(format!("sequence id expects a number, got {id:?}")),
            };
            if let Err(e) = f.finish(USAGE) {
                return Some(e.to_string());
            }
            select_sequence(app, player, id);
            None
        }
        Some("fit") => {
            let Some(id) = f.positional() else {
                return Some(USAGE.to_string());
            };
            let id = match id.parse::<u32>() {
                Ok(id) => id,
                Err(_) => return Some(format!("sequence id expects a number, got {id:?}")),
            };
            let Some(name) = f.positional() else {
                return Some(USAGE.to_string());
            };
            let fit = match name.parse::<nle_core::Fit>() {
                Ok(fit) => fit,
                Err(e) => return Some(e),
            };
            if let Err(e) = f.finish(USAGE) {
                return Some(e.to_string());
            }
            match app.project.set_fit(id, fit) {
                Ok(desc) => {
                    if !persist_and_refresh(app, player) {
                        return None;
                    }
                    Some(desc)
                }
                Err(e) => Some(format!("fit failed: {e}")),
            }
        }
        Some("audio-source") => {
            let Some(id) = f.positional() else {
                return Some(USAGE.to_string());
            };
            let id = match id.parse::<u32>() {
                Ok(id) => id,
                Err(_) => return Some(format!("sequence id expects a number, got {id:?}")),
            };
            let Some(source) = f.positional() else {
                return Some(USAGE.to_string());
            };
            let source = match source.parse::<nle_core::AudioSource>() {
                Ok(source) => source,
                Err(e) => return Some(e),
            };
            if let Err(e) = f.finish(USAGE) {
                return Some(e.to_string());
            }
            match app.project.set_audio_source(id, source) {
                Ok(desc) => {
                    if !persist_and_refresh(app, player) {
                        return None;
                    }
                    Some(desc)
                }
                Err(e) => Some(format!("audio source failed: {e}")),
            }
        }
        Some("preset") => {
            let Some(id) = f.positional() else {
                return Some(USAGE.to_string());
            };
            let id = match id.parse::<u32>() {
                Ok(id) => id,
                Err(_) => return Some(format!("sequence id expects a number, got {id:?}")),
            };
            let inherit = f.take_bool("inherit");
            let tier = f.positional();
            if inherit && tier.is_some() {
                return Some("--inherit conflicts with an explicit tier".to_string());
            }
            let preset = match tier {
                Some(tier) => match QualityPreset::parse(&tier) {
                    Some(preset) => Some(preset),
                    None => {
                        return Some(format!("preset expects preview|balanced|max, got {tier:?}"));
                    }
                },
                None => None,
            };
            if !inherit && preset.is_none() {
                return Some(USAGE.to_string());
            }
            if let Err(e) = f.finish(USAGE) {
                return Some(e.to_string());
            }
            let desc = match preset {
                Some(preset) => app.project.set_export_preset(id, preset.into()),
                None => app.project.inherit_export_preset(id),
            };
            match desc {
                Ok(desc) => {
                    // Like `:sequence add`, nothing is written here: the
                    // standard refresh checks for a foreign write first and
                    // adopts it rather than clobbering it.
                    if !persist_and_refresh(app, player) {
                        return None;
                    }
                    Some(desc)
                }
                Err(e) => Some(format!("preset failed: {e}")),
            }
        }
        Some("audio") => {
            let normalize = match f.take_opt("normalize") {
                None => None,
                Some(None) => Some(true),
                Some(Some(value)) => match value.as_str() {
                    "true" => Some(true),
                    "false" => Some(false),
                    _ => {
                        return Some(format!("--normalize expects true|false, got {value:?}"));
                    }
                },
            };
            let parse_fade = |name: &str, f: &mut action::Flags| match f.take(name) {
                Some(value) => nle_core::parse_time(&value)
                    .map(Some)
                    .map_err(|e| format!("invalid --{name} {value:?} ({e})")),
                None => Ok(None),
            };
            let fade_in = match parse_fade("fade-in", f) {
                Ok(v) => v,
                Err(e) => return Some(e),
            };
            let fade_out = match parse_fade("fade-out", f) {
                Ok(v) => v,
                Err(e) => return Some(e),
            };
            if let Err(e) = f.finish(AUDIO_USAGE) {
                return Some(e.to_string());
            }
            if normalize.is_none() && fade_in.is_none() && fade_out.is_none() {
                let sequence = app.project.active_sequence();
                return Some(format!(
                    "#{} {} · audio {}",
                    sequence.id,
                    sequence.name,
                    sequence.audio.summary()
                ));
            }
            let mut audio = app.project.audio;
            if let Some(normalize) = normalize {
                audio.normalize = normalize;
            }
            if let Some(fade_in) = fade_in {
                audio.fade_in = fade_in;
            }
            if let Some(fade_out) = fade_out {
                audio.fade_out = fade_out;
            }
            match app.project.set_audio(audio) {
                Ok(desc) => {
                    // `set_audio` already wrote the project and its history;
                    // mark only those two seen before the standard refresh so
                    // it does not read our own write as foreign. The register
                    // was untouched, so a `nile yank` must stay foreign.
                    app.note_project();
                    app.note_history();
                    if !persist_and_refresh(app, player) {
                        return None;
                    }
                    Some(desc)
                }
                Err(e) => Some(audio_failed(app, e)),
            }
        }
        Some("add") => {
            let Some(name) = f.positional() else {
                return Some(USAGE.to_string());
            };
            let parse_u32 = |flag: &str, value: Option<String>| match value {
                Some(v) => v
                    .parse::<u32>()
                    .map(Some)
                    .map_err(|_| format!("--{flag} expects a number, got {v:?}")),
                None => Ok(None),
            };
            let width = match parse_u32("width", f.take("width")) {
                Ok(w) => w,
                Err(e) => return Some(e),
            };
            let height = match parse_u32("height", f.take("height")) {
                Ok(h) => h,
                Err(e) => return Some(e),
            };
            let canvas = match f.take("canvas") {
                Some(name) => match name.parse::<nle_core::CanvasPreset>() {
                    Ok(canvas) => Some(canvas),
                    Err(e) => return Some(e),
                },
                None => None,
            };
            if canvas.is_some() && (width.is_some() || height.is_some()) {
                return Some("use --canvas or --width/--height, not both".to_string());
            }
            let video = match canvas {
                Some(canvas) => Some(canvas.size()),
                None => match (width, height) {
                    (Some(width), Some(height)) => Some(nle_core::VideoSettings { width, height }),
                    (None, None) => None,
                    _ => return Some("--width and --height go together".to_string()),
                },
            };
            if video
                .as_ref()
                .is_some_and(|video| video.width == 0 || video.height == 0)
            {
                return Some("--width and --height must be non-zero".to_string());
            }
            let fps = match f.take("fps") {
                Some(rate) => match crate::parse_fps_arg(&rate) {
                    Ok(rate) => Some(rate),
                    Err(e) => return Some(format!("{e}")),
                },
                None => None,
            };
            let fit = match f.take("fit") {
                Some(name) => match name.parse::<nle_core::Fit>() {
                    Ok(fit) => Some(fit),
                    Err(e) => return Some(e),
                },
                None => None,
            };
            let preset = match parse_preset(f) {
                Ok(preset) => preset,
                Err(e) => return Some(e),
            };
            if let Err(e) = f.finish(USAGE) {
                return Some(e.to_string());
            }
            let id = match app
                .project
                .add_sequence_with_fit(name.clone(), fps, video, preset, fit)
            {
                Ok(id) => id,
                Err(e) => return Some(e.to_string()),
            };
            if !persist_and_refresh(app, player) {
                return None;
            }
            Some(format!(
                "sequence #{id} {name} added (not active — `:sequence use {id}`)"
            ))
        }
        Some("derive") => {
            let from = match f.take("from") {
                Some(value) => match value.parse::<u32>() {
                    Ok(id) => id,
                    Err(_) => return Some(format!("--from expects a number, got {value:?}")),
                },
                None => return Some(USAGE.to_string()),
            };
            let Some(name) = f.take("name") else {
                return Some(USAGE.to_string());
            };
            let size = f.take("size");
            let canvas = match f.take("canvas") {
                Some(name) => match name.parse::<nle_core::CanvasPreset>() {
                    Ok(canvas) => Some(canvas),
                    Err(e) => return Some(e),
                },
                None => None,
            };
            if canvas.is_some() && size.is_some() {
                return Some("use --canvas or --size, not both".to_string());
            }
            let video = match canvas {
                Some(canvas) => Some(canvas.size()),
                None => match size {
                    Some(size) => match crate::cmd::import::parse_size_arg(&size) {
                        Ok((width, height)) => Some(nle_core::VideoSettings { width, height }),
                        Err(e) => return Some(e.to_string()),
                    },
                    None => None,
                },
            };
            let fps = match f.take("fps") {
                Some(rate) => match crate::parse_fps_arg(&rate) {
                    Ok(rate) => Some(rate),
                    Err(e) => return Some(e.to_string()),
                },
                None => None,
            };
            let fit = match f.take("fit") {
                Some(name) => match name.parse::<nle_core::Fit>() {
                    Ok(fit) => Some(fit),
                    Err(e) => return Some(e),
                },
                None => None,
            };
            let preset = match parse_preset(f) {
                Ok(preset) => preset,
                Err(e) => return Some(e),
            };
            if let Err(e) = f.finish(USAGE) {
                return Some(e.to_string());
            }
            let id = match app.project.derive_sequence_with_fit(
                from,
                name.clone(),
                fps,
                video,
                preset,
                fit,
            ) {
                Ok(id) => id,
                Err(e) => return Some(e.to_string()),
            };
            if !persist_and_refresh(app, player) {
                return None;
            }
            Some(format!(
                "sequence #{id} {name} derived from #{from} (not active — `:sequence use {id}`)"
            ))
        }
        Some("regenerate") => {
            let Some(id) = f.positional() else {
                return Some(USAGE.to_string());
            };
            let id = match id.parse::<u32>() {
                Ok(id) => id,
                Err(_) => return Some(format!("sequence id expects a number, got {id:?}")),
            };
            let force = f.take_bool("force");
            let inherit = f.take_bool("inherit");
            let preset = match parse_preset(f) {
                Ok(preset) => preset,
                Err(e) => return Some(e),
            };
            if inherit && preset.is_some() {
                return Some("--inherit conflicts with --preset".to_string());
            }
            let choice = match preset {
                Some(preset) => Some(nle_core::PresetChoice::Pin(preset)),
                None if inherit => Some(nle_core::PresetChoice::Inherit),
                None => None,
            };
            if let Err(e) = f.finish(USAGE) {
                return Some(e.to_string());
            }
            let ui_before = app.snapshot_ui();
            match app
                .project
                .regenerate_sequence_with_preset(id, force, choice)
            {
                Ok(desc) => {
                    // The active sequence may have a new timeline: keep the
                    // track index in range and follow the clamped cursor.
                    if app.project.active_id() == id {
                        app.active_track = app
                            .active_track
                            .min(app.project.timeline.tracks.len().saturating_sub(1));
                        app.playhead = nle_core::secs_f64(&app.project.playhead);
                        app.follow_timeline();
                    }
                    persist_with_ui(app, player, ui_before).then_some(desc)
                }
                Err(e) => Some(format!("regenerate failed: {e}")),
            }
        }
        Some(id) => {
            let id = match id.parse::<u32>() {
                Ok(id) => id,
                Err(_) => {
                    return Some(format!("unknown sequence command: {id} — {USAGE}"));
                }
            };
            if let Err(e) = f.finish(USAGE) {
                return Some(e.to_string());
            }
            select_sequence(app, player, id);
            None
        }
    }
}
