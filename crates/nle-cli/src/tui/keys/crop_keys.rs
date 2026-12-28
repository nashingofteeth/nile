//! Effect-keyframe list: see any effect's keys, jump to one, add at the
//! playhead, edit parameters/time in the effect-key form, toggle ease or
//! delete. The crop-key behavior generalized to every effect kind.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use nle_core::action::EffectKeyParams;
use nle_core::time::{Seconds, format_seconds, grid_time, secs_f64};
use nle_core::timeline::{
    CropKey, CropWindow, Ease, Effect, EqKey, EqParams, ImageMatteKey, ImageMatteParams, LutKey,
    LutParams, MatteKey, MatteParams, OffsetKey, OffsetParams, ScaleKey, ScaleParams,
};
use nle_core::{Action, Project};

use crate::mpv::Mpv;

use super::super::actions::run_action;
use super::super::helpers::{clip_location, fx_target_by_id};
use super::super::state::{EffectKeysState, FxState};
use super::super::{App, Mode, Pending};
use super::normal_key;

/// One keyframe's snapshot, independent of its effect kind, so the list,
/// form, movement and markers share one shape. `set_key_rows` lowers it back
/// into the effect's typed key list.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EffectKeyRow {
    pub(crate) at: Seconds,
    pub(crate) ease: Ease,
    pub(crate) params: EffectKeyParams,
}

/// Return an effect's keyframe list as generic rows.
pub(crate) fn effect_key_rows(effect: &Effect) -> Vec<EffectKeyRow> {
    match effect {
        Effect::Crop { keys, .. } => keys
            .iter()
            .map(|k| EffectKeyRow {
                at: k.at,
                ease: k.ease,
                params: EffectKeyParams::Crop {
                    x: k.x,
                    y: k.y,
                    w: k.w,
                    h: k.h,
                },
            })
            .collect(),
        Effect::Scale { keys, .. } => keys
            .iter()
            .map(|k| EffectKeyRow {
                at: k.at,
                ease: k.ease,
                params: EffectKeyParams::Scale { w: k.w, h: k.h },
            })
            .collect(),
        Effect::Offset { keys, .. } => keys
            .iter()
            .map(|k| EffectKeyRow {
                at: k.at,
                ease: k.ease,
                params: EffectKeyParams::Offset { x: k.x, y: k.y },
            })
            .collect(),
        Effect::Matte { keys, .. } => keys
            .iter()
            .map(|k| EffectKeyRow {
                at: k.at,
                ease: k.ease,
                params: EffectKeyParams::Matte {
                    x: k.x,
                    y: k.y,
                    w: k.w,
                    h: k.h,
                    feather: k.feather,
                },
            })
            .collect(),
        Effect::Eq { keys, .. } => keys
            .iter()
            .map(|k| EffectKeyRow {
                at: k.at,
                ease: k.ease,
                params: EffectKeyParams::Eq {
                    brightness: k.brightness,
                    contrast: k.contrast,
                    saturation: k.saturation,
                    temperature: k.temperature,
                    tint: k.tint,
                    highlights: k.highlights,
                    shadows: k.shadows,
                },
            })
            .collect(),
        Effect::ImageMatte { keys, .. } => keys
            .iter()
            .map(|k| EffectKeyRow {
                at: k.at,
                ease: k.ease,
                params: EffectKeyParams::ImageMatte {
                    path: k.path.clone(),
                    channel: k.channel,
                    invert: k.invert,
                },
            })
            .collect(),
        Effect::Lut { keys, .. } => keys
            .iter()
            .map(|k| EffectKeyRow {
                at: k.at,
                ease: k.ease,
                params: EffectKeyParams::Lut {
                    path: k.path.clone(),
                },
            })
            .collect(),
    }
}

fn image_matte_rows(rows: &[EffectKeyRow]) -> Result<Vec<ImageMatteKey>, String> {
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let EffectKeyParams::ImageMatte {
            path,
            channel,
            invert,
        } = &row.params
        else {
            return Err("image-matte key params do not match the effect".to_string());
        };
        out.push(ImageMatteKey::new(
            row.at,
            row.ease,
            ImageMatteParams {
                path: path.clone(),
                channel: *channel,
                invert: *invert,
            },
        ));
    }
    Ok(out)
}

/// Replace an effect's typed key list from generic rows. Fails when a row's
/// snapshot does not match the effect kind (should never happen from the UI).
pub(crate) fn set_key_rows(effect: &mut Effect, rows: &[EffectKeyRow]) -> Result<(), String> {
    let kind = effect.kind();
    let mismatch = || format!("{kind} key params do not match the effect");
    match effect {
        Effect::Crop { keys, .. } => {
            let mut out = Vec::with_capacity(rows.len());
            for row in rows {
                let EffectKeyParams::Crop { x, y, w, h } = &row.params else {
                    return Err(mismatch());
                };
                out.push(CropKey::new(
                    row.at,
                    row.ease,
                    CropWindow {
                        x: *x,
                        y: *y,
                        w: *w,
                        h: *h,
                    },
                ));
            }
            *keys = out;
        }
        Effect::Scale { keys, .. } => {
            let mut out = Vec::with_capacity(rows.len());
            for row in rows {
                let EffectKeyParams::Scale { w, h } = &row.params else {
                    return Err(mismatch());
                };
                out.push(ScaleKey::new(
                    row.at,
                    row.ease,
                    ScaleParams { w: *w, h: *h },
                ));
            }
            *keys = out;
        }
        Effect::Offset { keys, .. } => {
            let mut out = Vec::with_capacity(rows.len());
            for row in rows {
                let EffectKeyParams::Offset { x, y } = &row.params else {
                    return Err(mismatch());
                };
                out.push(OffsetKey::new(
                    row.at,
                    row.ease,
                    OffsetParams { x: *x, y: *y },
                ));
            }
            *keys = out;
        }
        Effect::Matte { keys, .. } => set_matte_rows(keys, rows)?,
        Effect::Eq { keys, .. } => {
            let mut out = Vec::with_capacity(rows.len());
            for row in rows {
                let EffectKeyParams::Eq {
                    brightness,
                    contrast,
                    saturation,
                    temperature,
                    tint,
                    highlights,
                    shadows,
                } = &row.params
                else {
                    return Err(mismatch());
                };
                out.push(EqKey::new(
                    row.at,
                    row.ease,
                    EqParams {
                        brightness: *brightness,
                        contrast: *contrast,
                        saturation: *saturation,
                        temperature: *temperature,
                        tint: *tint,
                        highlights: *highlights,
                        shadows: *shadows,
                    },
                ));
            }
            *keys = out;
        }
        Effect::ImageMatte { keys, .. } => {
            *keys = image_matte_rows(rows)?;
        }
        Effect::Lut { keys, .. } => {
            let mut out = Vec::with_capacity(rows.len());
            for row in rows {
                let EffectKeyParams::Lut { path } = &row.params else {
                    return Err(mismatch());
                };
                out.push(LutKey::new(
                    row.at,
                    row.ease,
                    LutParams { path: path.clone() },
                ));
            }
            *keys = out;
        }
    }
    Ok(())
}

fn set_matte_rows(keys: &mut Vec<MatteKey>, rows: &[EffectKeyRow]) -> Result<(), String> {
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let EffectKeyParams::Matte {
            x,
            y,
            w,
            h,
            feather,
        } = &row.params
        else {
            return Err("matte key params do not match the effect".to_string());
        };
        out.push(MatteKey::new(
            row.at,
            row.ease,
            MatteParams {
                x: *x,
                y: *y,
                w: *w,
                h: *h,
                feather: *feather,
            },
        ));
    }
    *keys = out;
    Ok(())
}

/// Open the effect-key list for effect `effect` on `clip`.
pub(crate) fn open_effect_keys(app: &mut App, clip: u32, effect: usize) {
    let kind = fx_target_by_id(&app.project, clip)
        .and_then(|t| t.effects.get(effect))
        .map(Effect::kind)
        .unwrap_or("effect");
    app.count = None;
    app.mode = Mode::EffectKeys(EffectKeysState {
        clip,
        effect,
        sel: 0,
    });
    app.set_message(&format!("{kind} keys"));
}

pub(crate) fn effect_keys_key(app: &mut App, player: &dyn Mpv, key: KeyEvent) {
    let Mode::EffectKeys(state) = app.mode else {
        return;
    };
    let Some(list) = keys_of(app, state) else {
        back_to_fx(app, state);
        return;
    };
    let len = list.rows.len();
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
            if let Some(k) = list.rows.get(sel.saturating_sub(1)) {
                app.seek_to(player, secs_f64(&(list.start + (k.at - list.origin))));
            }
        }
        KeyCode::Down => {
            app.count = None;
            app.pending = Pending::None;
            let next = (sel + 1).min(len.saturating_sub(1));
            set_sel(app, next);
            if let Some(k) = list.rows.get(next) {
                app.seek_to(player, secs_f64(&(list.start + (k.at - list.origin))));
            }
        }
        KeyCode::Home => {
            app.count = None;
            app.pending = Pending::None;
            set_sel(app, 0);
            if let Some(k) = list.rows.first() {
                app.seek_to(player, secs_f64(&(list.start + (k.at - list.origin))));
            }
        }
        KeyCode::End => {
            app.count = None;
            app.pending = Pending::None;
            set_sel(app, len.saturating_sub(1));
            if let Some(k) = list.rows.last() {
                app.seek_to(player, secs_f64(&(list.start + (k.at - list.origin))));
            }
        }
        KeyCode::Enter => {
            app.count = None;
            app.pending = Pending::None;
            if let Some(k) = list.rows.get(sel).cloned() {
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

/// The key list plus the clip location needed to map key times to the
/// sequence (`at - origin` is clip-local; + start is sequence time).
struct KeyList {
    kind: &'static str,
    rows: Vec<EffectKeyRow>,
    origin: Seconds,
    start: Seconds,
}

fn keys_of(app: &App, state: EffectKeysState) -> Option<KeyList> {
    let target = fx_target_by_id(&app.project, state.clip)?;
    let effect = target.effects.get(state.effect)?;
    let (_, _, start) = clip_location(&app.project, state.clip)?;
    Some(KeyList {
        kind: effect.kind(),
        rows: effect_key_rows(effect),
        origin: effect.origin(),
        start,
    })
}

fn set_sel(app: &mut App, sel: usize) {
    if let Mode::EffectKeys(state) = &mut app.mode {
        state.sel = sel;
    }
}

fn back_to_fx(app: &mut App, state: EffectKeysState) {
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
    edit: impl FnOnce(&mut Vec<EffectKeyRow>),
) -> Result<(Effect, &'static str), String> {
    let clip = fx_target_by_id(project, clip).ok_or_else(|| "clip is gone".to_string())?;
    let mut next = clip
        .effects
        .get(effect)
        .cloned()
        .ok_or_else(|| "effect is gone".to_string())?;
    let kind = next.kind();
    let mut rows = effect_key_rows(&next);
    edit(&mut rows);
    set_key_rows(&mut next, &rows)?;
    if let Some(why) = next.validation_error() {
        return Err(format!("{kind} key: {why}"));
    }
    Ok((next, kind))
}

fn add_key(app: &mut App, player: &dyn Mpv, state: EffectKeysState) {
    let Some(target) = fx_target_by_id(&app.project, state.clip) else {
        return;
    };
    let Some(effect) = target.effects.get(state.effect) else {
        return;
    };
    let kind = effect.kind();
    let Some((_, _, start)) = clip_location(&app.project, state.clip) else {
        return;
    };
    let grid = grid_time(app.project.fps.as_ref(), app.playhead);
    let local = if grid > start {
        grid - start
    } else {
        Seconds::from_integer(0)
    };
    let params = EffectKeyParams::from_resolved(&effect.at(local));
    let applied = run_action(
        app,
        player,
        &Action::EffectKey {
            track: app.active(),
            clip: state.clip,
            at: app.playhead,
            params,
            ease: Ease::Linear,
        },
    );
    if !applied {
        return;
    }
    let sel = fx_target_by_id(&app.project, state.clip)
        .and_then(|t| {
            let effect = t.effects.get(state.effect)?;
            let authored = local + effect.origin();
            let rows = effect_key_rows(effect);
            rows.binary_search_by(|k| k.at.cmp(&authored)).ok()
        })
        .unwrap_or(0);
    set_sel(app, sel);
    app.set_message(&format!("{kind} key added"));
}

fn toggle_ease(app: &mut App, player: &dyn Mpv, state: EffectKeysState, sel: usize) {
    let Ok((effect, kind)) = modified_effect(&app.project, state.clip, state.effect, |rows| {
        if let Some(k) = rows.get_mut(sel) {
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
        app.set_message(&format!("{kind} key ease"));
    }
}

fn delete_key(app: &mut App, player: &dyn Mpv, state: EffectKeysState, sel: usize) {
    let Some(list) = keys_of(app, state) else {
        return;
    };
    if list.rows.len() <= 1 {
        app.set_message(&format!(
            "a keyed {} needs at least one key — remove the {} effect instead",
            list.kind, list.kind
        ));
        return;
    }
    let Ok((effect, kind)) = modified_effect(&app.project, state.clip, state.effect, |rows| {
        if sel < rows.len() {
            rows.remove(sel);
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
        set_sel(app, sel.min(list.rows.len().saturating_sub(2)));
        app.set_message(&format!("{kind} key deleted"));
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
    state: EffectKeysState,
    sel: usize,
    delta: Seconds,
) {
    let Some(list) = keys_of(app, state) else {
        return;
    };
    let Some(k) = list.rows.get(sel) else { return };
    move_key_to(app, player, state, sel, k.at + delta);
}

fn move_to_playhead(app: &mut App, player: &dyn Mpv, state: EffectKeysState, sel: usize) {
    let Some(list) = keys_of(app, state) else {
        return;
    };
    let local_f = (app.playhead - secs_f64(&list.start)).max(0.0);
    let local = grid_time(app.project.fps.as_ref(), local_f);
    move_key_to(app, player, state, sel, local + list.origin);
}

/// Move key `sel` to authored time `new_at`. Times are clip-relative in the
/// list/form; the sequence start never enters the bounds test. A target in a
/// head extension's pre-authored hold rebases the effect line to the visible
/// head first, so the key lands at the same local time.
fn move_key_to(
    app: &mut App,
    player: &dyn Mpv,
    state: EffectKeysState,
    sel: usize,
    new_at: Seconds,
) {
    let Some(list) = keys_of(app, state) else {
        return;
    };
    let Some(k) = list.rows.get(sel).cloned() else {
        return;
    };
    let Some(target) = fx_target_by_id(&app.project, state.clip) else {
        return;
    };
    let kind = list.kind;
    let duration = target.duration;
    let local = new_at - list.origin;
    if local < Seconds::from_integer(0) || local >= duration {
        app.set_message(&format!(
            "{kind} key must stay inside the clip's visible span (0..{} s)",
            format_seconds(&duration)
        ));
        return;
    }
    let mut next = match target.effects.get(state.effect) {
        Some(effect) => effect.clone(),
        None => return,
    };
    let rebase = new_at < Seconds::from_integer(0);
    if rebase && !next.rebase_crop_to_head() {
        app.set_message(&format!("{kind} key time is out of range"));
        return;
    }
    let mut rows = effect_key_rows(&next);
    let target_at = if rebase { local } else { new_at };
    if rows
        .iter()
        .enumerate()
        .any(|(i, other)| i != sel && other.at == target_at)
    {
        app.set_message(&format!(
            "another {kind} key is already at {} s",
            format_seconds(&local)
        ));
        return;
    }
    if sel < rows.len() {
        rows.remove(sel);
    }
    let moved = EffectKeyRow { at: target_at, ..k };
    match rows.binary_search_by(|probe| probe.at.cmp(&moved.at)) {
        Ok(i) => rows[i] = moved.clone(),
        Err(i) => rows.insert(i, moved.clone()),
    }
    if let Err(msg) = set_key_rows(&mut next, &rows) {
        app.set_message(&msg);
        return;
    }
    if let Some(why) = next.validation_error() {
        app.set_message(&format!("{kind} key: {why}"));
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
        let new_sel = fx_target_by_id(&app.project, state.clip)
            .and_then(|t| t.effects.get(state.effect))
            .and_then(|effect| {
                let authored = local + effect.origin();
                let rows = effect_key_rows(effect);
                rows.binary_search_by(|probe| probe.at.cmp(&authored)).ok()
            })
            .unwrap_or(0);
        set_sel(app, new_sel);
        app.set_message(&format!("{kind} key moved to {} s", format_seconds(&local)));
    }
}

mod form;
pub(crate) use form::{apply_effect_key_form, open_key_form};
