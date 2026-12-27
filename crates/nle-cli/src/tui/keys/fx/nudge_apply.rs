//! Live and staged application of keyboard nudges for effect and effect-key
//! forms: existing rows go through `Action::AddEffect`, new rows stay staged.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use nle_core::Action;
use nle_core::action::EffectKeyParams;
use nle_core::time::{Seconds, format_seconds, grid_time, secs_f64};
use nle_core::timeline::Effect;

use crate::mpv::Mpv;

use super::super::super::actions::run_action;
use super::super::super::helpers::{fx_state, fx_target_by_id};
use super::super::super::state::{FxField, FxForm, KeyframeForm, Nudge};
use super::super::super::{App, Mode};
use super::super::crop_keys::{EffectKeyRow, effect_key_rows, set_key_rows};

use super::nudge::{NudgeRequest, ParamUpdate, nudge_param};

fn parse_field(field: &FxField) -> Result<f64, String> {
    let text = field.effective().trim();
    if text.is_empty() {
        return Err(format!(
            "{} must be a number",
            field.label.trim_end_matches(" %")
        ));
    }
    let value: f64 = text
        .parse()
        .map_err(|_| format!("{} must be a number", field.label.trim_end_matches(" %")))?;
    if !value.is_finite() {
        return Err(format!(
            "{} must be a number",
            field.label.trim_end_matches(" %")
        ));
    }
    Ok(value)
}

fn staged_values(form: &FxForm, kind: &str, offset: usize) -> Result<Vec<f64>, String> {
    let at = |i: usize| -> Result<f64, String> {
        let field = form
            .fields
            .get(i)
            .ok_or_else(|| "form field is gone".to_string())?;
        parse_field(field)
    };
    match kind {
        "crop" => {
            let x = at(offset)?;
            let y = at(offset + 1)?;
            let width = form.fields.get(offset + 2);
            let height = form.fields.get(offset + 3);
            let blank = |f: Option<&FxField>| f.is_some_and(|f| f.effective().trim().is_empty());
            let w = if blank(width) {
                100.0 - x
            } else {
                at(offset + 2)?
            };
            let h = if blank(height) {
                100.0 - y
            } else {
                at(offset + 3)?
            };
            Ok(vec![x, y, w, h])
        }
        "scale" => Ok(vec![at(offset)?, at(offset + 1)?]),
        "offset" => Ok(vec![at(offset)?, at(offset + 1)?]),
        "matte" => {
            let x = at(offset)?;
            let y = at(offset + 1)?;
            let width = form.fields.get(offset + 2);
            let height = form.fields.get(offset + 3);
            let blank = |f: Option<&FxField>| f.is_some_and(|f| f.effective().trim().is_empty());
            let w = if blank(width) {
                100.0 - x
            } else {
                at(offset + 2)?
            };
            let h = if blank(height) {
                100.0 - y
            } else {
                at(offset + 3)?
            };
            Ok(vec![x, y, w, h, at(offset + 4)?])
        }
        "eq" => (offset..offset + 7).map(at).collect(),
        _ => Ok(Vec::new()),
    }
}

fn effect_params(effect: &Effect) -> Option<(&'static str, Vec<f64>)> {
    match effect {
        Effect::Crop { x, y, w, h, .. } => Some(("crop", vec![*x, *y, *w, *h])),
        Effect::Scale { w, h, .. } => Some(("scale", vec![*w, *h])),
        Effect::Offset { x, y, .. } => Some(("offset", vec![*x, *y])),
        Effect::Matte {
            x,
            y,
            w,
            h,
            feather,
            ..
        } => Some(("matte", vec![*x, *y, *w, *h, *feather])),
        Effect::Eq {
            brightness,
            contrast,
            saturation,
            temperature,
            tint,
            highlights,
            shadows,
            ..
        } => Some((
            "eq",
            vec![
                *brightness,
                *contrast,
                *saturation,
                *temperature,
                *tint,
                *highlights,
                *shadows,
            ],
        )),
        Effect::ImageMatte { .. } | Effect::Lut { .. } => None,
    }
}

fn params_values(params: &EffectKeyParams) -> Option<(&'static str, Vec<f64>)> {
    match params {
        EffectKeyParams::Crop { x, y, w, h } => Some(("crop", vec![*x, *y, *w, *h])),
        EffectKeyParams::Scale { w, h } => Some(("scale", vec![*w, *h])),
        EffectKeyParams::Offset { x, y } => Some(("offset", vec![*x, *y])),
        EffectKeyParams::Matte {
            x,
            y,
            w,
            h,
            feather,
        } => Some(("matte", vec![*x, *y, *w, *h, *feather])),
        EffectKeyParams::Eq {
            brightness,
            contrast,
            saturation,
            temperature,
            tint,
            highlights,
            shadows,
        } => Some((
            "eq",
            vec![
                *brightness,
                *contrast,
                *saturation,
                *temperature,
                *tint,
                *highlights,
                *shadows,
            ],
        )),
        EffectKeyParams::ImageMatte { .. } | EffectKeyParams::Lut { .. } => None,
    }
}

fn apply_effect_updates(effect: &mut Effect, updates: &[ParamUpdate]) -> bool {
    let set = |slot: &mut f64, rel: usize, want: usize, value: f64| -> bool {
        if rel == want {
            *slot = value;
            true
        } else {
            false
        }
    };
    for update in updates {
        let matched = match effect {
            Effect::Crop { x, y, w, h, .. } => [
                set(x, update.rel, 0, update.value),
                set(y, update.rel, 1, update.value),
                set(w, update.rel, 2, update.value),
                set(h, update.rel, 3, update.value),
            ]
            .into_iter()
            .any(|hit| hit),
            Effect::Scale { w, h, .. } => [
                set(w, update.rel, 0, update.value),
                set(h, update.rel, 1, update.value),
            ]
            .into_iter()
            .any(|hit| hit),
            Effect::Offset { x, y, .. } => [
                set(x, update.rel, 0, update.value),
                set(y, update.rel, 1, update.value),
            ]
            .into_iter()
            .any(|hit| hit),
            Effect::Matte {
                x,
                y,
                w,
                h,
                feather,
                ..
            } => [
                set(x, update.rel, 0, update.value),
                set(y, update.rel, 1, update.value),
                set(w, update.rel, 2, update.value),
                set(h, update.rel, 3, update.value),
                set(feather, update.rel, 4, update.value),
            ]
            .into_iter()
            .any(|hit| hit),
            Effect::Eq {
                brightness,
                contrast,
                saturation,
                temperature,
                tint,
                highlights,
                shadows,
                ..
            } => [
                set(brightness, update.rel, 0, update.value),
                set(contrast, update.rel, 1, update.value),
                set(saturation, update.rel, 2, update.value),
                set(temperature, update.rel, 3, update.value),
                set(tint, update.rel, 4, update.value),
                set(highlights, update.rel, 5, update.value),
                set(shadows, update.rel, 6, update.value),
            ]
            .into_iter()
            .any(|hit| hit),
            Effect::ImageMatte { .. } | Effect::Lut { .. } => false,
        };
        if !matched {
            return false;
        }
    }
    true
}

fn apply_key_param_updates(params: &mut EffectKeyParams, updates: &[ParamUpdate]) -> bool {
    let set = |slot: &mut f64, rel: usize, want: usize, value: f64| -> bool {
        if rel == want {
            *slot = value;
            true
        } else {
            false
        }
    };
    for update in updates {
        let matched = match params {
            EffectKeyParams::Crop { x, y, w, h } => [
                set(x, update.rel, 0, update.value),
                set(y, update.rel, 1, update.value),
                set(w, update.rel, 2, update.value),
                set(h, update.rel, 3, update.value),
            ]
            .into_iter()
            .any(|hit| hit),
            EffectKeyParams::Scale { w, h } => [
                set(w, update.rel, 0, update.value),
                set(h, update.rel, 1, update.value),
            ]
            .into_iter()
            .any(|hit| hit),
            EffectKeyParams::Offset { x, y } => [
                set(x, update.rel, 0, update.value),
                set(y, update.rel, 1, update.value),
            ]
            .into_iter()
            .any(|hit| hit),
            EffectKeyParams::Matte {
                x,
                y,
                w,
                h,
                feather,
            } => [
                set(x, update.rel, 0, update.value),
                set(y, update.rel, 1, update.value),
                set(w, update.rel, 2, update.value),
                set(h, update.rel, 3, update.value),
                set(feather, update.rel, 4, update.value),
            ]
            .into_iter()
            .any(|hit| hit),
            EffectKeyParams::Eq {
                brightness,
                contrast,
                saturation,
                temperature,
                tint,
                highlights,
                shadows,
            } => [
                set(brightness, update.rel, 0, update.value),
                set(contrast, update.rel, 1, update.value),
                set(saturation, update.rel, 2, update.value),
                set(temperature, update.rel, 3, update.value),
                set(tint, update.rel, 4, update.value),
                set(highlights, update.rel, 5, update.value),
                set(shadows, update.rel, 6, update.value),
            ]
            .into_iter()
            .any(|hit| hit),
            EffectKeyParams::ImageMatte { .. } | EffectKeyParams::Lut { .. } => false,
        };
        if !matched {
            return false;
        }
    }
    true
}

fn apply_field_updates(app: &mut App, updates: &[ParamUpdate], offset: usize) {
    let Mode::Fx(st) = &mut app.mode else {
        return;
    };
    let Some(form) = st.form.as_mut() else {
        return;
    };
    for update in updates {
        if let Some(field) = form.fields.get_mut(offset + update.rel) {
            field.value.clear();
            field.previous = Some(update.text.clone());
            field.nudged = false;
        }
    }
}

/// A live nudge on an existing static effect form.
fn nudge_live_effect(
    app: &mut App,
    player: &dyn Mpv,
    form: &FxForm,
    index: usize,
    delta: f64,
    spec: Nudge,
) -> bool {
    let Some(clip) = fx_state(app).map(|s| s.clip) else {
        return false;
    };
    let Some(effect) = fx_target_by_id(&app.project, clip)
        .and_then(|t| t.effects.get(index))
        .cloned()
    else {
        app.fail("effect is gone");
        return false;
    };
    let Some((kind, current)) = effect_params(&effect) else {
        return false;
    };
    let Some(field) = form.fields.get(form.focus) else {
        return false;
    };
    let base = match parse_field(field) {
        Ok(v) => v,
        Err(msg) => {
            app.fail(&msg);
            return false;
        }
    };
    let updates = nudge_param(NudgeRequest {
        kind,
        rel: form.focus,
        base,
        delta,
        spec,
        current: &current,
        lock: form.lock,
        aspect: form.aspect,
    });
    if updates.is_empty() {
        return false;
    }
    let mut next = effect.clone();
    if !apply_effect_updates(&mut next, &updates) {
        return false;
    }
    if let Some(why) = next.validation_error() {
        app.fail(why);
        return false;
    }
    if next == effect {
        apply_field_updates(app, &updates, 0);
        app.set_message(&format!("{} unchanged", form.kind));
        return false;
    }
    let applied = run_action(
        app,
        player,
        &Action::AddEffect {
            track: app.active(),
            clip,
            effect: next,
            index: Some(index),
        },
    );
    if applied {
        apply_field_updates(app, &updates, 0);
    }
    applied
}

/// A live nudge on one parameter of an existing keyframe.
fn nudge_live_key_param(
    app: &mut App,
    player: &dyn Mpv,
    form: &FxForm,
    kf: &KeyframeForm,
    delta: f64,
    spec: Nudge,
) -> bool {
    let Some(clip_row) = fx_target_by_id(&app.project, kf.clip) else {
        app.fail("clip is gone");
        return false;
    };
    let Some(effect) = clip_row.effects.get(kf.effect).cloned() else {
        app.fail("effect is gone");
        return false;
    };
    let kind = effect.kind();
    let Some(old_at) = kf.existing_at else {
        return false;
    };
    let rows = effect_key_rows(&effect);
    let Ok(idx) = rows.binary_search_by(|k| k.at.cmp(&old_at)) else {
        app.fail("key is gone");
        return false;
    };
    let Some((param_kind, current)) = params_values(&rows[idx].params) else {
        return false;
    };
    let Some(rel) = form.focus.checked_sub(1) else {
        return false;
    };
    let Some(field) = form.fields.get(form.focus) else {
        return false;
    };
    let base = match parse_field(field) {
        Ok(v) => v,
        Err(msg) => {
            app.fail(&msg);
            return false;
        }
    };
    let updates = nudge_param(NudgeRequest {
        kind: param_kind,
        rel,
        base,
        delta,
        spec,
        current: &current,
        lock: false,
        aspect: form.aspect,
    });
    if updates.is_empty() {
        return false;
    }
    let mut next_params = rows[idx].params.clone();
    if !apply_key_param_updates(&mut next_params, &updates) {
        return false;
    }
    let mut next_rows = rows;
    next_rows[idx].params = next_params;
    let mut next = effect.clone();
    if let Err(msg) = set_key_rows(&mut next, &next_rows) {
        app.fail(&msg);
        return false;
    }
    if let Some(why) = next.validation_error() {
        app.fail(&format!("{kind} key: {why}"));
        return false;
    }
    if next == effect {
        apply_field_updates(app, &updates, 1);
        app.set_message(&format!("{kind} key unchanged"));
        return false;
    }
    let applied = run_action(
        app,
        player,
        &Action::AddEffect {
            track: app.active(),
            clip: kf.clip,
            effect: next,
            index: Some(kf.effect),
        },
    );
    if applied {
        apply_field_updates(app, &updates, 1);
    }
    applied
}

fn time_delta(app: &App, coarse: bool) -> Option<f64> {
    if coarse {
        Some(1.0)
    } else {
        app.project.fps.map(|fps| 1.0 / secs_f64(&fps))
    }
}

/// Move one key row to `target_at`, rebasing into a head extension when
/// needed; returns the updated effect and the moved key's new list index.
fn move_key_row(
    effect: &Effect,
    rows: Vec<EffectKeyRow>,
    idx: usize,
    old_row: EffectKeyRow,
    target_at: Seconds,
    rebase: bool,
    local: Seconds,
) -> Result<(Effect, usize), String> {
    let kind = effect.kind();
    let collision = || {
        format!(
            "another {kind} key is already at {} s",
            format_seconds(&local)
        )
    };
    let mut next = effect.clone();
    let mut remaining = rows;
    remaining.remove(idx);
    set_key_rows(&mut next, &remaining)?;
    if rebase && !next.rebase_crop_to_head() {
        return Err(format!("{kind} key time is out of range"));
    }
    let mut placed = effect_key_rows(&next);
    if placed.iter().any(|row| row.at == target_at) {
        return Err(collision());
    }
    let moved = EffectKeyRow {
        at: target_at,
        ..old_row
    };
    let new_sel = match placed.binary_search_by(|row| row.at.cmp(&target_at)) {
        Ok(_) => return Err(collision()),
        Err(i) => {
            placed.insert(i, moved);
            i
        }
    };
    set_key_rows(&mut next, &placed)?;
    if let Some(why) = next.validation_error() {
        return Err(format!("{kind} key: {why}"));
    }
    Ok((next, new_sel))
}

/// A live nudge on an existing keyframe's clip-relative time.
fn nudge_live_key_time(
    app: &mut App,
    player: &dyn Mpv,
    form: &FxForm,
    kf: &KeyframeForm,
    dir: i8,
    coarse: bool,
) -> bool {
    let Some(clip) = fx_target_by_id(&app.project, kf.clip) else {
        app.fail("clip is gone");
        return false;
    };
    let Some(effect) = clip.effects.get(kf.effect).cloned() else {
        app.fail("effect is gone");
        return false;
    };
    let kind = effect.kind();
    let origin = effect.origin();
    let duration = clip.duration;
    let Some(old_at) = kf.existing_at else {
        return false;
    };
    let rows = effect_key_rows(&effect);
    let Ok(idx) = rows.binary_search_by(|k| k.at.cmp(&old_at)) else {
        app.fail("key is gone");
        return false;
    };
    let old_row = rows[idx].clone();
    let Some(field) = form.fields.first() else {
        return false;
    };
    let base = match parse_field(field) {
        Ok(v) => v,
        Err(msg) => {
            app.fail(&msg);
            return false;
        }
    };
    let Some(delta) = time_delta(app, coarse) else {
        app.fail("sequence has no fps — cannot move by frame");
        return false;
    };
    let local = grid_time(app.project.fps.as_ref(), base + dir as f64 * delta);
    if local < Seconds::from_integer(0) || local >= duration {
        app.fail(&format!(
            "{kind} key must stay inside the clip's visible span (0..{} s)",
            format_seconds(&duration)
        ));
        return false;
    }
    let authored = local + origin;
    let rebase = authored < Seconds::from_integer(0);
    let target_at = if rebase { local } else { authored };
    if target_at == old_at {
        apply_time_update(app, format_seconds(&(old_at - origin)));
        app.set_message(&format!("{kind} key unchanged"));
        return false;
    }
    let (next, new_sel) = match move_key_row(&effect, rows, idx, old_row, target_at, rebase, local)
    {
        Ok(moved) => moved,
        Err(msg) => {
            app.fail(&msg);
            return false;
        }
    };
    let new_local = target_at - next.origin();
    let applied = run_action(
        app,
        player,
        &Action::AddEffect {
            track: app.active(),
            clip: kf.clip,
            effect: next,
            index: Some(kf.effect),
        },
    );
    if applied {
        apply_time_update(app, format_seconds(&new_local));
        if let Mode::Fx(st) = &mut app.mode
            && let Some(form) = st.form.as_mut()
            && let Some(k) = form.keyframe.as_mut()
        {
            k.existing_at = Some(target_at);
            k.return_sel = new_sel;
        }
        app.set_message(&format!(
            "{kind} key moved to {} s",
            format_seconds(&new_local)
        ));
    }
    applied
}

fn apply_time_update(app: &mut App, text: String) {
    let Mode::Fx(st) = &mut app.mode else {
        return;
    };
    let Some(form) = st.form.as_mut() else {
        return;
    };
    if let Some(field) = form.fields.first_mut() {
        field.value.clear();
        field.previous = Some(text);
        field.nudged = false;
    }
}

/// A staged nudge on a new key form's time field.
fn nudge_new_key_time(app: &mut App, form: &FxForm, dir: i8, coarse: bool) -> bool {
    let Some(kf) = &form.keyframe else {
        return false;
    };
    let Some(clip) = fx_target_by_id(&app.project, kf.clip) else {
        app.fail("clip is gone");
        return false;
    };
    let Some(effect) = clip.effects.get(kf.effect) else {
        app.fail("effect is gone");
        return false;
    };
    let kind = effect.kind();
    let duration = clip.duration;
    let Some(field) = form.fields.first() else {
        return false;
    };
    let base = match parse_field(field) {
        Ok(v) => v,
        Err(msg) => {
            app.fail(&msg);
            return false;
        }
    };
    let Some(delta) = time_delta(app, coarse) else {
        app.fail("sequence has no fps — cannot move by frame");
        return false;
    };
    let local = grid_time(app.project.fps.as_ref(), base + dir as f64 * delta);
    if local < Seconds::from_integer(0) || local >= duration {
        app.fail(&format!(
            "{kind} key must stay inside the clip's visible span (0..{} s)",
            format_seconds(&duration)
        ));
        return false;
    }
    let text = format_seconds(&local);
    if let Mode::Fx(st) = &mut app.mode
        && let Some(form) = st.form.as_mut()
        && let Some(field) = form.fields.first_mut()
    {
        field.value = text.clone();
        field.nudged = true;
    }
    app.set_message(&format!("{kind} key at {text} s"));
    true
}

/// A staged nudge on a new effect/key form (no target row yet).
fn nudge_staged(app: &mut App, form: &FxForm, focus: usize, delta: f64, spec: Nudge) -> bool {
    let kind = form.kind.strip_suffix(" key").unwrap_or(form.kind);
    let offset = if form.keyframe.is_some() { 1 } else { 0 };
    let Some(rel) = focus.checked_sub(offset) else {
        return false;
    };
    let mut current = match staged_values(form, kind, offset) {
        Ok(values) => values,
        Err(msg) => {
            app.fail(&msg);
            return false;
        }
    };
    // A fresh matte form leaves w/h blank, meaning 100 - x/y; moving x/y
    // keeps that implied size while shrinking it, so bound x/y by the 1%
    // minimum size rather than by the current implied width.
    if kind == "matte" && current.len() >= 5 {
        let blank = |i: usize| {
            form.fields
                .get(offset + i)
                .is_some_and(|f| f.effective().trim().is_empty())
        };
        if rel == 0 && blank(2) {
            current[2] = 1.0;
        }
        if rel == 1 && blank(3) {
            current[3] = 1.0;
        }
    }
    let Some(base) = current.get(rel).copied() else {
        return false;
    };
    let updates = nudge_param(NudgeRequest {
        kind,
        rel,
        base,
        delta,
        spec,
        current: &current,
        lock: form.lock,
        aspect: form.aspect,
    });
    if updates.is_empty() {
        return false;
    }
    if let Mode::Fx(st) = &mut app.mode
        && let Some(form) = st.form.as_mut()
    {
        for update in &updates {
            if let Some(field) = form.fields.get_mut(offset + update.rel) {
                field.value = update.text.clone();
                field.nudged = true;
            }
        }
    }
    true
}

/// Route a `←`/`→` key while an effect or effect-key form is open.
pub(crate) fn nudge_form(app: &mut App, player: &dyn Mpv, key: KeyEvent) {
    let dir = match key.code {
        KeyCode::Left => -1,
        KeyCode::Right => 1,
        _ => return,
    };
    let coarse = key
        .modifiers
        .intersects(KeyModifiers::SHIFT | KeyModifiers::CONTROL);
    let Some(form) = fx_state(app).and_then(|s| s.form.clone()) else {
        return;
    };
    let Some(field) = form.fields.get(form.focus) else {
        return;
    };
    let Some(spec) = field.nudge else {
        return;
    };
    if spec == Nudge::Time {
        if let Some(kf) = form.keyframe.clone() {
            if kf.existing_at.is_some() {
                nudge_live_key_time(app, player, &form, &kf, dir, coarse);
            } else {
                nudge_new_key_time(app, &form, dir, coarse);
            }
        }
        return;
    }
    let Some(step) = spec.step(coarse) else {
        return;
    };
    let delta = dir as f64 * step;
    if let Some(kf) = form.keyframe.clone() {
        if kf.existing_at.is_some() {
            nudge_live_key_param(app, player, &form, &kf, delta, spec);
        } else if form.focus > 0 {
            nudge_staged(app, &form, form.focus, delta, spec);
        }
    } else if let Some(index) = form.editing {
        nudge_live_effect(app, player, &form, index, delta, spec);
    } else {
        nudge_staged(app, &form, form.focus, delta, spec);
    }
}
