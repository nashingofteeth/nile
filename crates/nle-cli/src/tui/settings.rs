//! The settings panel: the active sequence's fit, export preset, sound
//! source, audio post and read-only summary. Values are read live from the
//! project; the mode only carries the selected row.

use nle_core::format_seconds;

use super::state::SettingsState;
use super::{App, Mode};

/// One row of the settings panel, in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingField {
    Fit,
    ExportPreset,
    AudioSource,
    Normalize,
    FadeIn,
    FadeOut,
    Fps,
    Canvas,
    Project,
    Nested,
}

pub(crate) const SETTING_FIELDS: [SettingField; 10] = [
    SettingField::Fit,
    SettingField::ExportPreset,
    SettingField::AudioSource,
    SettingField::Normalize,
    SettingField::FadeIn,
    SettingField::FadeOut,
    SettingField::Fps,
    SettingField::Canvas,
    SettingField::Project,
    SettingField::Nested,
];

impl SettingField {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Fit => "fit",
            Self::ExportPreset => "preset",
            Self::AudioSource => "sound",
            Self::Normalize => "normalize",
            Self::FadeIn => "fade in",
            Self::FadeOut => "fade out",
            Self::Fps => "fps",
            Self::Canvas => "canvas",
            Self::Project => "project",
            Self::Nested => "nested",
        }
    }

    pub(crate) fn value(self, app: &App) -> String {
        let sequence = app.project.active_sequence();
        match self {
            Self::Fit => sequence.fit.label().to_string(),
            Self::ExportPreset => sequence.export_preset.label().to_string(),
            Self::AudioSource => sequence.audio_source.label().to_string(),
            Self::Normalize => {
                if sequence.audio.normalize {
                    "on".to_string()
                } else {
                    "off".to_string()
                }
            }
            Self::FadeIn => format!("{} s", format_seconds(&sequence.audio.fade_in)),
            Self::FadeOut => format!("{} s", format_seconds(&sequence.audio.fade_out)),
            Self::Fps => sequence
                .fps
                .map(|fps| format!("{}/{} fps", fps.numer(), fps.denom()))
                .unwrap_or_else(|| "no fps".into()),
            Self::Canvas => sequence
                .video
                .as_ref()
                .map(|video| format!("{}×{}", video.width, video.height))
                .unwrap_or_else(|| "no size".into()),
            Self::Project => format!(
                "{} sequence(s) · {} asset(s)",
                app.project.sequences.len(),
                app.project.media.len()
            ),
            Self::Nested => {
                let (count, total) = crate::cmd::project::nested_spans(sequence);
                if count == 0 {
                    "none".into()
                } else {
                    format!("{count} span(s) · {} s", format_seconds(&total))
                }
            }
        }
    }

    /// Editable rows: cycles on Enter/Space, or prefill the fade command.
    pub(crate) fn editable(self) -> bool {
        !matches!(
            self,
            Self::Fps | Self::Canvas | Self::Project | Self::Nested
        )
    }
}

/// The selected field, clamped to the row list.
pub(crate) fn selected(app: &App) -> Option<SettingField> {
    match &app.mode {
        Mode::Settings(state) => Some(SETTING_FIELDS[state.sel.min(SETTING_FIELDS.len() - 1)]),
        _ => None,
    }
}

pub(crate) fn move_sel(app: &mut App, delta: isize) {
    if let Mode::Settings(state) = &mut app.mode {
        state.sel =
            (state.sel as isize + delta).clamp(0, (SETTING_FIELDS.len() - 1) as isize) as usize;
    }
}

pub(crate) fn set_sel(app: &mut App, sel: usize) {
    if let Mode::Settings(state) = &mut app.mode {
        state.sel = sel.min(SETTING_FIELDS.len() - 1);
    }
}

/// Open (or toggle closed) the settings panel.
pub(crate) fn open_settings(app: &mut App) {
    if matches!(app.mode, Mode::Settings(_)) {
        close_settings(app);
    } else {
        app.mode = Mode::Settings(SettingsState { sel: 0 });
        app.set_message("settings");
    }
}

pub(crate) fn close_settings(app: &mut App) {
    app.mode = Mode::Normal;
    app.set_message("timeline");
}
