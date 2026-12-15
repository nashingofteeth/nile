//! Crop keyframe list: see a keyed crop's keys, jump to one, add at the
//! playhead, edit geometry/time in the crop-key form, toggle ease or delete.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use nle_core::time::{Seconds, format_seconds, grid_time, secs_f64};
use nle_core::timeline::{CropKey, Ease, Effect};
use nle_core::{Action, Project};

use crate::mpv::Mpv;

use super::super::actions::run_action;
use super::super::helpers::{clip_by_id, clip_location};
use super::super::state::{CropKeysState, FieldKind, FxField, FxForm, FxState, KeyframeForm};
use super::super::{App, Mode};
use super::normal_key;

/// Open the crop-key list for crop effect `effect` on `clip`.
pub(crate) fn open_crop_keys(app: &mut App, clip: u32, effect: usize) {
    app.count = None;
    app.mode = Mode::CropKeys(CropKeysState {
        clip,
        effect,
        sel: 0,
    });
    app.set_message("crop keys");
}

pub(crate) fn crop_keys_key(app: &mut App, player: &dyn Mpv, key: KeyEvent) {
    let Mode::CropKeys(state) = app.mode else {
        return;
    };
    let Some((keys, origin, start)) = keys_of(app, state) else {
        back_to_fx(app, state);
        return;
    };
    let len = keys.len();
    let sel = state.sel.min(len.saturating_sub(1));
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => {
            app.count = None;
            back_to_fx(app, state);
        }
        // List motion is Up/Down (and Home/End); j/k, h/l and every other
        // Normal motion forward to normal_key so the timeline still navigates.
        KeyCode::Up => {
            app.count = None;
            set_sel(app, sel.saturating_sub(1));
            if let Some(k) = keys.get(sel.saturating_sub(1)) {
                app.seek_to(player, secs_f64(&(start + (k.at - origin))));
            }
        }
        KeyCode::Down => {
            app.count = None;
            let next = (sel + 1).min(len.saturating_sub(1));
            set_sel(app, next);
            if let Some(k) = keys.get(next) {
                app.seek_to(player, secs_f64(&(start + (k.at - origin))));
            }
        }
        KeyCode::Home => {
            app.count = None;
            set_sel(app, 0);
            if let Some(k) = keys.first() {
                app.seek_to(player, secs_f64(&(start + (k.at - origin))));
            }
        }
        KeyCode::End => {
            app.count = None;
            set_sel(app, len.saturating_sub(1));
            if let Some(k) = keys.last() {
                app.seek_to(player, secs_f64(&(start + (k.at - origin))));
            }
        }
        KeyCode::Enter => {
            app.count = None;
            if let Some(k) = keys.get(sel).cloned() {
                open_key_form(app, state.clip, state.effect, Some(&k), sel);
            } else {
                app.set_message("no key to edit — press a to add one");
            }
        }
        KeyCode::Char('a') => {
            app.count = None;
            add_key(app, player, state);
        }
        KeyCode::Char('e') => {
            app.count = None;
            toggle_ease(app, player, state, sel);
        }
        KeyCode::Char('x') => {
            app.count = None;
            delete_key(app, player, state, sel);
        }
        // Move the selected key in time: arrows are unbound in Normal, so
        // Left/Right = one frame and Shift/Ctrl+Left/Right = one second; m
        // lands on the playhead. All other Normal motions stay untouched.
        KeyCode::Left => {
            let step = app.count.take().unwrap_or(1).max(1) as f64;
            let delta = if key
                .modifiers
                .intersects(KeyModifiers::SHIFT | KeyModifiers::CONTROL)
            {
                -step
            } else {
                match frame_delta(app, -step) {
                    Some(d) => d,
                    None => {
                        app.set_message("sequence has no fps — cannot move by frame");
                        return;
                    }
                }
            };
            move_selected(app, player, state, sel, delta);
        }
        KeyCode::Right => {
            let step = app.count.take().unwrap_or(1).max(1) as f64;
            let delta = if key
                .modifiers
                .intersects(KeyModifiers::SHIFT | KeyModifiers::CONTROL)
            {
                step
            } else {
                match frame_delta(app, step) {
                    Some(d) => d,
                    None => {
                        app.set_message("sequence has no fps — cannot move by frame");
                        return;
                    }
                }
            };
            move_selected(app, player, state, sel, delta);
        }
        KeyCode::Char('m') => {
            app.count = None;
            move_to_playhead(app, player, state, sel);
        }
        _ => {
            // Restore a count consumed above? Only the intercepted keys
            // consume it; forward the event unchanged so Normal sees its own
            // digits/count semantics.
            normal_key(app, player, key);
        }
    }
}

fn keys_of(app: &App, state: CropKeysState) -> Option<(Vec<CropKey>, Seconds, Seconds)> {
    let clip = clip_by_id(&app.project, state.clip)?;
    let Some(Effect::Crop { keys, origin, .. }) = clip.effects.get(state.effect) else {
        return None;
    };
    let (_, _, start) = clip_location(&app.project, state.clip)?;
    Some((keys.clone(), *origin, start))
}

fn set_sel(app: &mut App, sel: usize) {
    if let Mode::CropKeys(state) = &mut app.mode {
        state.sel = sel;
    }
}

fn back_to_fx(app: &mut App, state: CropKeysState) {
    app.mode = Mode::Fx(FxState {
        clip: state.clip,
        sel: state.effect,
        form: None,
    });
    app.set_message("effects");
}

fn modified_effect(
    project: &Project,
    clip: u32,
    effect: usize,
    edit: impl FnOnce(&mut Vec<CropKey>),
) -> Result<Effect, String> {
    let clip = clip_by_id(project, clip).ok_or_else(|| "clip is gone".to_string())?;
    let mut next = clip
        .effects
        .get(effect)
        .cloned()
        .ok_or_else(|| "crop effect is gone".to_string())?;
    let Effect::Crop { keys, .. } = &mut next else {
        return Err("not a crop effect".to_string());
    };
    edit(keys);
    if let Some(why) = next.validation_error() {
        return Err(format!("crop key: {why}"));
    }
    Ok(next)
}

fn add_key(app: &mut App, player: &dyn Mpv, state: CropKeysState) {
    let Some(clip) = clip_by_id(&app.project, state.clip) else {
        return;
    };
    let duration = clip.duration();
    let Some((_, _, start)) = clip_location(&app.project, state.clip) else {
        return;
    };
    let Some(Effect::Crop { origin, .. }) = clip.effects.get(state.effect) else {
        return;
    };
    let origin = *origin;
    let grid = grid_time(app.project.fps.as_ref(), app.playhead);
    let local = if grid > start {
        grid - start
    } else {
        Seconds::from_integer(0)
    };
    let Some(win) = clip.effects[state.effect].crop_window_at(local, duration) else {
        app.set_message("no crop window at the playhead");
        return;
    };
    let applied = run_action(
        app,
        player,
        &Action::CropKey {
            track: app.active(),
            clip: state.clip,
            at: app.playhead,
            x: win.x,
            y: win.y,
            w: win.w,
            h: win.h,
            ease: Ease::Linear,
        },
    );
    if !applied {
        return;
    }
    let authored = grid - start + origin;
    let sel = clip_by_id(&app.project, state.clip)
        .and_then(|c| match c.effects.get(state.effect) {
            Some(Effect::Crop { keys, .. }) => keys.binary_search_by(|k| k.at.cmp(&authored)).ok(),
            _ => None,
        })
        .unwrap_or(0);
    set_sel(app, sel);
    app.set_message("crop key added");
}

fn toggle_ease(app: &mut App, player: &dyn Mpv, state: CropKeysState, sel: usize) {
    let Ok(effect) = modified_effect(&app.project, state.clip, state.effect, |keys| {
        if let Some(k) = keys.get_mut(sel) {
            k.ease = if k.ease == Ease::Linear {
                Ease::Smoothstep
            } else {
                Ease::Linear
            };
        }
    }) else {
        return;
    };
    if run_action(
        app,
        player,
        &Action::AddEffect {
            track: app.active(),
            clip: state.clip,
            effect,
            index: Some(state.effect),
        },
    ) {
        app.set_message("crop key ease");
    }
}

fn delete_key(app: &mut App, player: &dyn Mpv, state: CropKeysState, sel: usize) {
    let Some((keys, _, _)) = keys_of(app, state) else {
        return;
    };
    if keys.len() <= 1 {
        app.set_message("a keyed crop needs at least one key — remove the crop effect instead");
        return;
    }
    let Ok(effect) = modified_effect(&app.project, state.clip, state.effect, |keys| {
        if sel < keys.len() {
            keys.remove(sel);
        }
    }) else {
        return;
    };
    if run_action(
        app,
        player,
        &Action::AddEffect {
            track: app.active(),
            clip: state.clip,
            effect,
            index: Some(state.effect),
        },
    ) {
        set_sel(app, sel.min(keys.len().saturating_sub(2)));
        app.set_message("crop key deleted");
    }
}

/// Seconds for `frames` at the project fps, or `None` without an fps.
fn frame_delta(app: &App, frames: f64) -> Option<f64> {
    let fps = app.project.fps?;
    Some(frames / secs_f64(&fps))
}

fn move_selected(
    app: &mut App,
    player: &dyn Mpv,
    state: CropKeysState,
    sel: usize,
    delta_seconds: f64,
) {
    let Some((keys, origin, start)) = keys_of(app, state) else {
        return;
    };
    let Some(k) = keys.get(sel) else { return };
    let seq = start + (k.at - origin);
    let fps = app.project.fps;
    let grid = grid_time(fps.as_ref(), secs_f64(&seq) + delta_seconds);
    move_selected_to(app, player, state, sel, grid);
}

fn move_to_playhead(app: &mut App, player: &dyn Mpv, state: CropKeysState, sel: usize) {
    let fps = app.project.fps;
    let grid = grid_time(fps.as_ref(), app.playhead);
    move_selected_to(app, player, state, sel, grid);
}

fn move_selected_to(
    app: &mut App,
    player: &dyn Mpv,
    state: CropKeysState,
    sel: usize,
    grid: Seconds,
) {
    let Some((keys, origin, start)) = keys_of(app, state) else {
        return;
    };
    let Some(k) = keys.get(sel).cloned() else {
        return;
    };
    let Some(clip) = clip_by_id(&app.project, state.clip) else {
        return;
    };
    let duration = clip.duration();
    let authored = grid - start + origin;
    if authored < Seconds::from_integer(0) || grid < start || grid >= start + duration {
        app.set_message("crop key must stay inside the clip's visible span");
        return;
    }
    if keys
        .iter()
        .enumerate()
        .any(|(i, other)| i != sel && other.at == authored)
    {
        app.set_message(&format!(
            "another crop key is already at {} s",
            format_seconds(&(start + (authored - origin)))
        ));
        return;
    }
    let moved = CropKey {
        at: authored,
        ..k.clone()
    };
    let Ok(effect) = modified_effect(&app.project, state.clip, state.effect, |keys| {
        keys.remove(sel);
        match keys.binary_search_by(|probe| probe.at.cmp(&moved.at)) {
            Ok(i) => keys[i] = moved.clone(),
            Err(i) => keys.insert(i, moved.clone()),
        }
    }) else {
        return;
    };
    if run_action(
        app,
        player,
        &Action::AddEffect {
            track: app.active(),
            clip: state.clip,
            effect,
            index: Some(state.effect),
        },
    ) {
        let new_sel = clip_by_id(&app.project, state.clip)
            .and_then(|c| match c.effects.get(state.effect) {
                Some(Effect::Crop { keys, .. }) => {
                    keys.binary_search_by(|probe| probe.at.cmp(&moved.at)).ok()
                }
                _ => None,
            })
            .unwrap_or(0);
        set_sel(app, new_sel);
        app.set_message(&format!(
            "crop key moved to {} s",
            format_seconds(&(start + (moved.at - origin)))
        ));
    }
}

/// Open the crop-key form for `key` (edit) or `None` (add at the playhead).
pub(crate) fn open_key_form(
    app: &mut App,
    clip: u32,
    effect: usize,
    key: Option<&CropKey>,
    return_sel: usize,
) {
    let Some((_, _, start)) = clip_location(&app.project, clip) else {
        return;
    };
    let Some(c) = clip_by_id(&app.project, clip) else {
        return;
    };
    let Some(Effect::Crop { origin, .. }) = c.effects.get(effect) else {
        app.set_message("crop effect vanished");
        return;
    };
    let (seq_time, x, y, w, h, ease, existing_at) = if let Some(k) = key {
        (
            start + (k.at - *origin),
            k.x,
            k.y,
            k.w,
            k.h,
            k.ease,
            Some(k.at),
        )
    } else {
        let grid = grid_time(app.project.fps.as_ref(), app.playhead);
        let local = if grid > start {
            grid - start
        } else {
            Seconds::from_integer(0)
        };
        let Some(win) = c.effects[effect].crop_window_at(local, c.duration()) else {
            app.set_message("no crop window at the playhead");
            return;
        };
        (grid, win.x, win.y, win.w, win.h, Ease::Linear, None)
    };
    let field = |label, previous: String, key: char| FxField {
        label,
        value: String::new(),
        previous: Some(previous),
        kind: FieldKind::Float,
        key: Some(key),
    };
    let fields = vec![
        field("time s", format!("{}", secs_f64(&seq_time)), 't'),
        field("x %", format!("{x}"), 'x'),
        field("y %", format!("{y}"), 'y'),
        field("width %", format!("{w}"), 'w'),
        field("height %", format!("{h}"), 'h'),
    ];
    let editing = key.map(|_| effect);
    app.mode = Mode::Fx(FxState {
        clip,
        sel: effect,
        form: Some(FxForm {
            kind: "crop key",
            fields,
            focus: 0,
            editing,
            lock: false,
            aspect: 1.0,
            keyframe: Some(KeyframeForm {
                clip,
                effect,
                existing_at,
                ease,
                return_sel,
            }),
        }),
    });
    app.set_message(if key.is_some() {
        "edit crop key"
    } else {
        "new crop key"
    });
}

/// Apply the crop-key form: validate, update the key list in one effect
/// replacement, then return to the list with the edited key selected.
pub(crate) fn apply_crop_key_form(app: &mut App, player: &dyn Mpv, form: &FxForm) -> bool {
    let Some(kf) = &form.keyframe else {
        return false;
    };
    let value = |i: usize| form.fields.get(i).map_or("", FxField::effective);
    let parse = |i: usize, what: &str| -> Result<f64, String> {
        value(i)
            .trim()
            .parse::<f64>()
            .map_err(|_| format!("{what} must be a number"))
    };
    let parsed = (|| -> Result<(f64, f64, f64, f64, f64), String> {
        Ok((
            parse(0, "time")?,
            parse(1, "crop x")?,
            parse(2, "crop y")?,
            parse(3, "crop width")?,
            parse(4, "crop height")?,
        ))
    })();
    let (time, x, y, w, h) = match parsed {
        Ok(v) => v,
        Err(msg) => {
            app.fail(&msg);
            return false;
        }
    };
    let Some((_, _, start)) = clip_location(&app.project, kf.clip) else {
        app.fail("clip is gone");
        return false;
    };
    let Some(clip) = clip_by_id(&app.project, kf.clip) else {
        app.fail("clip is gone");
        return false;
    };
    let Some(Effect::Crop { origin, .. }) = clip.effects.get(kf.effect) else {
        app.fail("crop effect is gone");
        return false;
    };
    let origin = *origin;
    let duration = clip.duration();
    let grid = grid_time(app.project.fps.as_ref(), time);
    let authored = grid - start + origin;
    if authored < Seconds::from_integer(0) {
        app.fail("crop key is outside the clip");
        return false;
    }
    if (grid < start || grid >= start + duration)
        && !kf.existing_at.is_some_and(|old| old == authored)
    {
        app.fail("crop key must be inside the clip's visible span");
        return false;
    }
    let Some(snapped) = (CropKey {
        at: authored,
        x,
        y,
        w,
        h,
        ease: kf.ease,
    })
    .snapped_h() else {
        app.fail("crop key height does not fit below y (use a rung)");
        return false;
    };
    let key = CropKey {
        at: authored,
        x,
        y,
        w,
        h: snapped,
        ease: kf.ease,
    };
    let mut effect = clip.effects[kf.effect].clone();
    let Effect::Crop { keys, .. } = &mut effect else {
        return false;
    };
    if let Some(old) = kf.existing_at
        && let Ok(i) = keys.binary_search_by(|k| k.at.cmp(&old))
    {
        keys.remove(i);
    }
    match keys.binary_search_by(|k| k.at.cmp(&key.at)) {
        Ok(i) => keys[i] = key.clone(),
        Err(i) => keys.insert(i, key.clone()),
    }
    if let Some(why) = effect.validation_error() {
        app.fail(&format!("crop key: {why}"));
        return false;
    }
    let applied = run_action(
        app,
        player,
        &Action::AddEffect {
            track: app.active(),
            clip: kf.clip,
            effect,
            index: Some(kf.effect),
        },
    );
    if applied {
        let sel = clip_by_id(&app.project, kf.clip)
            .and_then(|c| match c.effects.get(kf.effect) {
                Some(Effect::Crop { keys, .. }) => {
                    keys.binary_search_by(|k| k.at.cmp(&key.at)).ok()
                }
                _ => None,
            })
            .unwrap_or(kf.return_sel);
        app.mode = Mode::CropKeys(CropKeysState {
            clip: kf.clip,
            effect: kf.effect,
            sel,
        });
        app.set_message("crop key");
    }
    applied
}
