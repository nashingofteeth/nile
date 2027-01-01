//! The transition menu: type/dip color, frames and rate percent.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use nle_core::action::parse_dip_color;
use nle_core::timeline::{Rgb, TransitionKind};
use nle_core::{Action, TransitionLen, secs_f64};

use crate::mpv::Mpv;

use super::super::super::actions::run_action;
use super::super::super::state::{TransitionFocus, TransitionForm};
use super::super::super::{App, Mode};

/// The blend at the playhead on the active track: id, start, kind, frames.
pub(crate) fn transition_target(app: &App) -> Option<(u32, f64, TransitionKind, i64)> {
    let fps = app.project.fps?;
    let (_, tr, start) = app
        .project
        .transition_at(app.active(), app.playhead)
        .ok()
        .flatten()?;
    let frames = (tr.dur * fps).round().to_integer();
    Some((tr.id, secs_f64(&start), tr.kind, frames))
}

/// Open the transition menu, optionally pre-filled with a frame count and
/// focused on a chosen row (the frames row by default, the rate row for `r`).
pub(crate) fn open_transition_form(
    app: &mut App,
    prefill: Option<i64>,
    focus: Option<TransitionFocus>,
) {
    let Some((id, start, kind, current)) = transition_target(app) else {
        app.set_message("move the playhead onto a transition to change it");
        return;
    };
    let color = match kind {
        TransitionKind::Dip { color } => format!("#{}", color.hex()),
        _ => "white".to_string(),
    };
    app.mode = Mode::Transition(TransitionForm {
        id,
        start,
        kind,
        current_kind: kind,
        color,
        frames: prefill.map(|n| n.to_string()).unwrap_or_default(),
        rate: String::new(),
        current,
        focus: focus.unwrap_or(TransitionFocus::Frames),
    });
    // The form's keys live in `hints_for`; the message only names the target.
    app.set_message(&format!("transition #{id}"));
}

fn sync_dip_color(form: &mut TransitionForm) {
    if let TransitionKind::Dip { color } = &mut form.kind
        && let Ok(rgb) = parse_dip_color(form.color.trim())
    {
        *color = rgb;
    }
}

fn is_named_color_prefix(text: &str) -> bool {
    !text.is_empty() && ("white".starts_with(text) || "black".starts_with(text))
}

fn cycle_transition_kind(form: &mut TransitionForm, right: bool) {
    let next = match (form.kind, right) {
        (TransitionKind::Dissolve, true) => TransitionKind::FadeBlack,
        (TransitionKind::FadeBlack, true) => TransitionKind::Dip { color: Rgb::WHITE },
        (TransitionKind::Dip { .. }, true) => TransitionKind::Dissolve,
        (TransitionKind::Dissolve, false) => TransitionKind::Dip { color: Rgb::WHITE },
        (TransitionKind::FadeBlack, false) => TransitionKind::Dissolve,
        (TransitionKind::Dip { .. }, false) => TransitionKind::FadeBlack,
    };
    let entering_dip = matches!(next, TransitionKind::Dip { .. })
        && !matches!(form.kind, TransitionKind::Dip { .. });
    form.kind = next;
    if entering_dip {
        form.color = "white".to_string();
    }
}

fn transition_text_mut(form: &mut TransitionForm) -> Option<&mut String> {
    match form.focus {
        TransitionFocus::Color => Some(&mut form.color),
        TransitionFocus::Frames => Some(&mut form.frames),
        TransitionFocus::Rate => Some(&mut form.rate),
        TransitionFocus::Type => None,
    }
}

/// Transition menu keys: tab/arrows move rows, left/right or `t` cycles type,
/// focused text fields accept their own characters, enter applies and esc
/// closes without changing the blend.
pub(crate) fn transition_form_key(app: &mut App, player: &dyn Mpv, key: KeyEvent) {
    match key.code {
        KeyCode::Esc => {
            app.mode = Mode::Normal;
            app.set_message("timeline");
        }
        KeyCode::Enter => apply_transition_form(app, player),
        KeyCode::Tab | KeyCode::Down => {
            if let Mode::Transition(f) = &mut app.mode {
                f.focus = f.focus.next();
            }
        }
        KeyCode::BackTab | KeyCode::Up => {
            if let Mode::Transition(f) = &mut app.mode {
                f.focus = f.focus.prev();
            }
        }
        KeyCode::Left | KeyCode::Right => {
            if let Mode::Transition(f) = &mut app.mode {
                cycle_transition_kind(f, key.code == KeyCode::Right);
            }
        }
        KeyCode::Backspace => {
            if let Mode::Transition(f) = &mut app.mode {
                if let Some(text) = transition_text_mut(f) {
                    text.pop();
                }
                sync_dip_color(f);
            }
        }
        KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            if let Mode::Transition(f) = &mut app.mode {
                if let Some(text) = transition_text_mut(f) {
                    text.clear();
                }
                sync_dip_color(f);
            }
        }
        KeyCode::Char(c) => {
            if let Mode::Transition(f) = &mut app.mode {
                let text_field = f.focus == TransitionFocus::Color
                    && matches!(f.kind, TransitionKind::Dip { .. });
                if c == 't' {
                    let completes_named =
                        text_field && is_named_color_prefix(&format!("{}{}", f.color, c));
                    if !completes_named {
                        cycle_transition_kind(f, true);
                        return;
                    }
                }
                match f.focus {
                    TransitionFocus::Color
                        if text_field && (c.is_ascii_alphanumeric() || c == '#') =>
                    {
                        f.color.push(c);
                        sync_dip_color(f);
                    }
                    TransitionFocus::Frames if c.is_ascii_digit() => f.frames.push(c),
                    TransitionFocus::Rate if c.is_ascii_digit() || c == '.' => f.rate.push(c),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

pub(crate) fn apply_transition_form(app: &mut App, player: &dyn Mpv) {
    let Some(form) = (match &app.mode {
        Mode::Transition(f) => Some(f.clone()),
        _ => None,
    }) else {
        return;
    };
    let kind = match form.kind {
        TransitionKind::Dip { .. } => match parse_dip_color(form.color.trim()) {
            Ok(color) => TransitionKind::Dip { color },
            Err(err) => {
                app.fail(&err.to_string().replacen("--color", "dip color", 1));
                return;
            }
        },
        other => other,
    };
    let frames_text = form.frames.trim();
    let rate_text = form.rate.trim();
    if !frames_text.is_empty() && !rate_text.is_empty() {
        app.fail("use frames or rate, not both");
        return;
    }
    let len = if !frames_text.is_empty() {
        let frames = match frames_text.parse::<i64>() {
            Ok(n) => n,
            Err(_) => {
                app.fail("frames must be a whole number");
                return;
            }
        };
        if frames < 1 {
            app.fail("frames must be at least 1");
            return;
        }
        Some(TransitionLen::Frames(frames))
    } else if !rate_text.is_empty() {
        let percent = match rate_text.parse::<f64>() {
            Ok(p) if p.is_finite() && p > 0.0 => p,
            Ok(_) => {
                app.fail("rate must be positive");
                return;
            }
            Err(_) => {
                app.fail("rate must be a number");
                return;
            }
        };
        Some(TransitionLen::Percent(percent))
    } else {
        None
    };
    if len.is_none() && kind == form.current_kind {
        app.mode = Mode::Normal;
        app.set_message(&format!("transition #{} unchanged", form.id));
        return;
    }
    if run_action(
        app,
        player,
        &Action::Transition {
            track: app.active(),
            at: form.start,
            kind: Some(kind),
            len,
        },
    ) {
        app.mode = Mode::Normal;
    }
}
