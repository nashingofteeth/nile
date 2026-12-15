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
use super::super::{App, Mode, Pending};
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
            app.pending = Pending::None;
            back_to_fx(app, state);
        }
        // List motion is Up/Down (and Home/End); j/k, h/l and every other
        // Normal motion forward to normal_key so the timeline still navigates.
        KeyCode::Up => {
            app.count = None;
            app.pending = Pending::None;
            set_sel(app, sel.saturating_sub(1));
            if let Some(k) = keys.get(sel.saturating_sub(1)) {
                app.seek_to(player, secs_f64(&(start + (k.at - origin))));
            }
        }
        KeyCode::Down => {
            app.count = None;
            app.pending = Pending::None;
            let next = (sel + 1).min(len.saturating_sub(1));
            set_sel(app, next);
            if let Some(k) = keys.get(next) {
                app.seek_to(player, secs_f64(&(start + (k.at - origin))));
            }
        }
        KeyCode::Home => {
            app.count = None;
            app.pending = Pending::None;
            set_sel(app, 0);
            if let Some(k) = keys.first() {
                app.seek_to(player, secs_f64(&(start + (k.at - origin))));
            }
        }
        KeyCode::End => {
            app.count = None;
            app.pending = Pending::None;
            set_sel(app, len.saturating_sub(1));
            if let Some(k) = keys.last() {
                app.seek_to(player, secs_f64(&(start + (k.at - origin))));
            }
        }
        KeyCode::Enter => {
            app.count = None;
            app.pending = Pending::None;
            if let Some(k) = keys.get(sel).cloned() {
                open_key_form(app, state.clip, state.effect, Some(&k), sel);
            } else {
                app.set_message("no key to edit — press a to add one");
            }
        }
        KeyCode::Char('a') => {
            app.count = None;
            app.pending = Pending::None;
            add_key(app, player, state);
        }
        KeyCode::Char('e') => {
            app.count = None;
            app.pending = Pending::None;
            toggle_ease(app, player, state, sel);
        }
        KeyCode::Char('x') => {
            app.count = None;
            app.pending = Pending::None;
            delete_key(app, player, state, sel);
        }
        // Move the selected key in time: arrows are unbound in Normal, so
        // Left/Right = one frame and Shift/Ctrl+Left/Right = one second; m
        // lands on the playhead. All other Normal motions stay untouched.
        KeyCode::Left | KeyCode::Right => {
            app.pending = Pending::None;
            let right = key.code == KeyCode::Right;
            let mult = app.count.take().unwrap_or(1).max(1) as i64;
            let step = if key
                .modifiers
                .intersects(KeyModifiers::SHIFT | KeyModifiers::CONTROL)
            {
                Some(Seconds::from_integer(mult))
            } else {
                frame_seconds(app).map(|frame| frame * Seconds::from_integer(mult))
            };
            let Some(step) = step else {
                app.set_message("sequence has no fps — cannot move by frame");
                return;
            };
            move_selected(app, player, state, sel, if right { step } else { -step });
        }
        KeyCode::Char('m') => {
            app.count = None;
            app.pending = Pending::None;
            move_to_playhead(app, player, state, sel);
        }
        _ => normal_key(app, player, key),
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
    let sel = clip_by_id(&app.project, state.clip)
        .and_then(|c| match c.effects.get(state.effect) {
            Some(Effect::Crop { keys, origin, .. }) => {
                let authored = local + *origin;
                keys.binary_search_by(|k| k.at.cmp(&authored)).ok()
            }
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

/// One frame at the project fps, or `None` without an fps.
fn frame_seconds(app: &App) -> Option<Seconds> {
    let fps = app.project.fps?;
    Some(Seconds::from_integer(1) / fps)
}

fn move_selected(
    app: &mut App,
    player: &dyn Mpv,
    state: CropKeysState,
    sel: usize,
    delta: Seconds,
) {
    let Some((keys, _, _)) = keys_of(app, state) else {
        return;
    };
    let Some(k) = keys.get(sel) else { return };
    move_key_to(app, player, state, sel, k.at + delta);
}

fn move_to_playhead(app: &mut App, player: &dyn Mpv, state: CropKeysState, sel: usize) {
    let Some((_, origin, start)) = keys_of(app, state) else {
        return;
    };
    let local_f = (app.playhead - secs_f64(&start)).max(0.0);
    let local = grid_time(app.project.fps.as_ref(), local_f);
    move_key_to(app, player, state, sel, local + origin);
}

/// Move key `sel` to authored time `new_at`. Times are clip-relative in the
/// list/form; the sequence start never enters the bounds test. A target in a
/// head extension's pre-authored hold rebases the crop line to the visible
/// head first, so the key lands at the same local time.
fn move_key_to(app: &mut App, player: &dyn Mpv, state: CropKeysState, sel: usize, new_at: Seconds) {
    let Some((keys, origin, _)) = keys_of(app, state) else {
        return;
    };
    let Some(k) = keys.get(sel).cloned() else {
        return;
    };
    let Some(clip) = clip_by_id(&app.project, state.clip) else {
        return;
    };
    let duration = clip.duration();
    let local = new_at - origin;
    if local < Seconds::from_integer(0) || local >= duration {
        app.set_message(&format!(
            "crop key must stay inside the clip's visible span (0..{} s)",
            format_seconds(&duration)
        ));
        return;
    }
    let mut next = match clip.effects.get(state.effect) {
        Some(effect) => effect.clone(),
        None => return,
    };
    let rebase = new_at < Seconds::from_integer(0);
    if rebase && !next.rebase_crop_to_head() {
        app.set_message("crop key time is out of range");
        return;
    }
    let Effect::Crop {
        keys: effect_keys, ..
    } = &mut next
    else {
        return;
    };
    let target_at = if rebase { local } else { new_at };
    if effect_keys
        .iter()
        .enumerate()
        .any(|(i, other)| i != sel && other.at == target_at)
    {
        app.set_message(&format!(
            "another crop key is already at {} s",
            format_seconds(&local)
        ));
        return;
    }
    if sel < effect_keys.len() {
        effect_keys.remove(sel);
    }
    let moved = CropKey {
        at: target_at,
        ..k.clone()
    };
    match effect_keys.binary_search_by(|probe| probe.at.cmp(&moved.at)) {
        Ok(i) => effect_keys[i] = moved.clone(),
        Err(i) => effect_keys.insert(i, moved.clone()),
    }
    if let Some(why) = next.validation_error() {
        app.set_message(&format!("crop key: {why}"));
        return;
    }
    if run_action(
        app,
        player,
        &Action::AddEffect {
            track: app.active(),
            clip: state.clip,
            effect: next,
            index: Some(state.effect),
        },
    ) {
        let new_sel = clip_by_id(&app.project, state.clip)
            .and_then(|c| match c.effects.get(state.effect) {
                Some(Effect::Crop { keys, origin, .. }) => {
                    let authored = local + *origin;
                    keys.binary_search_by(|probe| probe.at.cmp(&authored)).ok()
                }
                _ => None,
            })
            .unwrap_or(0);
        set_sel(app, new_sel);
        app.set_message(&format!("crop key moved to {} s", format_seconds(&local)));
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
    let (local_time, x, y, w, h, ease, existing_at) = if let Some(k) = key {
        (k.at - *origin, k.x, k.y, k.w, k.h, k.ease, Some(k.at))
    } else {
        let local = grid_time(
            app.project.fps.as_ref(),
            (app.playhead - secs_f64(&start)).max(0.0),
        );
        let Some(win) = c.effects[effect].crop_window_at(local, c.duration()) else {
            app.set_message("no crop window at the playhead");
            return;
        };
        (local, win.x, win.y, win.w, win.h, Ease::Linear, None)
    };
    let field = |label, previous: String, key: char| FxField {
        label,
        value: String::new(),
        previous: Some(previous),
        kind: FieldKind::Float,
        key: Some(key),
    };
    let fields = vec![
        field("time s", format_seconds(&local_time), 't'),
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

/// Parse the crop-key form: time, x, y, width, height.
fn parse_crop_key_fields(form: &FxForm) -> Result<(f64, f64, f64, f64, f64), String> {
    let value = |i: usize| form.fields.get(i).map_or("", FxField::effective);
    let parse = |i: usize, what: &str| -> Result<f64, String> {
        value(i)
            .trim()
            .parse::<f64>()
            .map_err(|_| format!("{what} must be a number"))
    };
    Ok((
        parse(0, "time")?,
        parse(1, "crop x")?,
        parse(2, "crop y")?,
        parse(3, "crop width")?,
        parse(4, "crop height")?,
    ))
}

/// Apply the crop-key form: validate, update the key list in one effect
/// replacement, then return to the list with the edited key selected.
pub(crate) fn apply_crop_key_form(app: &mut App, player: &dyn Mpv, form: &FxForm) -> bool {
    let Some(kf) = &form.keyframe else {
        return false;
    };
    let (time, x, y, w, h) = match parse_crop_key_fields(form) {
        Ok(v) => v,
        Err(msg) => {
            app.fail(&msg);
            return false;
        }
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
    let local = grid_time(app.project.fps.as_ref(), time);
    let authored = local + origin;
    if (local < Seconds::from_integer(0) || local >= duration)
        && !kf.existing_at.is_some_and(|old| old == authored)
    {
        app.fail(&format!(
            "crop key must stay inside the clip's visible span (0..{} s)",
            format_seconds(&duration)
        ));
        return false;
    }
    // A head extension holds the base before authored 0. Authoring a key
    // there rebases the crop line onto the visible head: the key lands at
    // `local` and the existing keys shift with the line.
    let rebase = authored < Seconds::from_integer(0);
    let target_at = if rebase { local } else { authored };
    let Some(snapped) = (CropKey {
        at: target_at,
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
        at: target_at,
        x,
        y,
        w,
        h: snapped,
        ease: kf.ease,
    };
    let mut effect = clip.effects[kf.effect].clone();
    {
        let Effect::Crop { keys, .. } = &mut effect else {
            return false;
        };
        if let Some(old) = kf.existing_at
            && let Ok(i) = keys.binary_search_by(|k| k.at.cmp(&old))
        {
            keys.remove(i);
        }
    }
    if rebase && !effect.rebase_crop_to_head() {
        app.fail("crop key time is out of range");
        return false;
    }
    let Effect::Crop { keys, .. } = &mut effect else {
        return false;
    };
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
