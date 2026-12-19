//! The effect-key add/edit form: fields for the effect kind's parameters,
//! validation, and one `AddEffect` replacement on apply.

use nle_core::Action;
use nle_core::action::{EffectArgs, EffectKeyParams, effect_from_args};
use nle_core::time::{Seconds, format_seconds, grid_time, secs_f64};
use nle_core::timeline::{CropWindow, Ease};

use crate::mpv::Mpv;

use super::super::super::actions::run_action;
use super::super::super::helpers::{clip_by_id, clip_location};
use super::super::super::state::{
    EffectKeysState, FieldKind, FxField, FxForm, FxState, KeyframeForm,
};
use super::super::super::{App, Mode};
use super::{EffectKeyRow, effect_key_rows, set_key_rows};

/// Open the effect-key form for `key` (edit) or `None` (add at the playhead).
pub(crate) fn open_key_form(
    app: &mut App,
    clip: u32,
    effect: usize,
    key: Option<&EffectKeyRow>,
    return_sel: usize,
) {
    let Some((_, _, start)) = clip_location(&app.project, clip) else {
        return;
    };
    let Some(c) = clip_by_id(&app.project, clip) else {
        return;
    };
    let Some(effect_row) = c.effects.get(effect) else {
        app.set_message("effect vanished");
        return;
    };
    let origin = effect_row.origin();
    let (local_time, params, ease, existing_at) = if let Some(k) = key {
        (k.at - origin, k.params.clone(), k.ease, Some(k.at))
    } else {
        let local = grid_time(
            app.project.fps.as_ref(),
            (app.playhead - secs_f64(&start)).max(0.0),
        );
        (
            local,
            EffectKeyParams::from_resolved(&effect_row.at(local)),
            Ease::Linear,
            None,
        )
    };
    let mut fields = vec![field(
        "time s",
        format_seconds(&local_time),
        FieldKind::Float,
        Some('t'),
    )];
    fields.extend(param_fields(&params));
    let form_kind = key_form_kind(params.kind());
    let editing = key.map(|_| effect);
    app.mode = Mode::Fx(FxState {
        clip,
        sel: effect,
        form: Some(FxForm {
            kind: form_kind,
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
    let notice = if key.is_some() {
        format!("edit {form_kind}")
    } else {
        format!("new {form_kind}")
    };
    app.set_message(&notice);
}

/// One form field: the prior value is the blank-field fallback.
fn field(label: &'static str, previous: String, kind: FieldKind, key: Option<char>) -> FxField {
    FxField {
        label,
        value: String::new(),
        previous: Some(previous),
        kind,
        key,
    }
}

/// The kind-specific parameter fields for a key form, in canonical order.
fn param_fields(params: &EffectKeyParams) -> Vec<FxField> {
    let mut fields = Vec::new();
    match params {
        EffectKeyParams::Crop { x, y, w, h } => {
            fields.push(field("x %", format!("{x}"), FieldKind::Float, Some('x')));
            fields.push(field("y %", format!("{y}"), FieldKind::Float, Some('y')));
            fields.push(field(
                "width %",
                format!("{w}"),
                FieldKind::Float,
                Some('w'),
            ));
            fields.push(field(
                "height %",
                format!("{h}"),
                FieldKind::Float,
                Some('h'),
            ));
        }
        EffectKeyParams::Scale { w, h } => {
            fields.push(field(
                "width %",
                format!("{w}"),
                FieldKind::Float,
                Some('w'),
            ));
            fields.push(field(
                "height %",
                format!("{h}"),
                FieldKind::Float,
                Some('h'),
            ));
        }
        EffectKeyParams::Offset { x, y } => {
            fields.push(field("x %", format!("{x}"), FieldKind::Float, Some('x')));
            fields.push(field("y %", format!("{y}"), FieldKind::Float, Some('y')));
        }
        EffectKeyParams::Eq {
            brightness,
            contrast,
            saturation,
            temperature,
            tint,
            highlights,
            shadows,
        } => {
            fields.push(field(
                "brightness",
                format!("{brightness}"),
                FieldKind::Float,
                Some('b'),
            ));
            fields.push(field(
                "contrast",
                format!("{contrast}"),
                FieldKind::Float,
                Some('c'),
            ));
            fields.push(field(
                "saturation",
                format!("{saturation}"),
                FieldKind::Float,
                Some('s'),
            ));
            fields.push(field(
                "temperature K",
                format!("{temperature}"),
                FieldKind::Float,
                Some('k'),
            ));
            fields.push(field(
                "tint",
                format!("{tint}"),
                FieldKind::Float,
                Some('i'),
            ));
            fields.push(field(
                "highlights",
                format!("{highlights}"),
                FieldKind::Float,
                Some('h'),
            ));
            fields.push(field(
                "shadows",
                format!("{shadows}"),
                FieldKind::Float,
                Some('d'),
            ));
        }
        EffectKeyParams::Lut { path } => {
            fields.push(field("path", path.clone(), FieldKind::Path, None));
        }
    }
    fields
}

fn key_form_kind(kind: &str) -> &'static str {
    match kind {
        "crop" => "crop key",
        "scale" => "scale key",
        "offset" => "offset key",
        "eq" => "eq key",
        "lut" => "lut key",
        _ => "effect key",
    }
}

/// Parse the effect-key form: time plus the kind's own parameters, validated
/// through the shared CLI parser so both front-ends agree on bounds/defaults.
fn parse_key_fields(kind: &str, form: &FxForm) -> Result<(f64, EffectKeyParams), String> {
    let value = |i: usize| form.fields.get(i).map_or("", FxField::effective);
    let parse = |i: usize, what: &str| -> Result<f64, String> {
        value(i)
            .trim()
            .parse::<f64>()
            .map_err(|_| format!("{what} must be a number"))
    };
    let time = parse(0, "time")?;
    let args = match kind {
        "crop" => EffectArgs {
            x: Some(parse(1, "crop x")?),
            y: Some(parse(2, "crop y")?),
            w: Some(parse(3, "crop width")?),
            h: Some(parse(4, "crop height")?),
            ..Default::default()
        },
        "scale" => EffectArgs {
            w: Some(parse(1, "scale width")?),
            h: Some(parse(2, "scale height")?),
            ..Default::default()
        },
        "offset" => EffectArgs {
            x: Some(parse(1, "offset x")?),
            y: Some(parse(2, "offset y")?),
            ..Default::default()
        },
        "eq" => EffectArgs {
            brightness: Some(parse(1, "eq brightness")?),
            contrast: Some(parse(2, "eq contrast")?),
            saturation: Some(parse(3, "eq saturation")?),
            temperature: Some(parse(4, "eq temperature")?),
            tint: Some(parse(5, "eq tint")?),
            highlights: Some(parse(6, "eq highlights")?),
            shadows: Some(parse(7, "eq shadows")?),
            ..Default::default()
        },
        "lut" => EffectArgs {
            path: Some(value(1).to_string()),
            ..Default::default()
        },
        other => return Err(format!("unknown effect {other:?}")),
    };
    let effect = effect_from_args(kind, args).map_err(|e| e.to_string())?;
    let mut params = EffectKeyParams::from_effect(&effect);
    if let EffectKeyParams::Crop { y, h, .. } = &params {
        let snapped = (CropWindow {
            x: 0.0,
            y: *y,
            w: 1.0,
            h: *h,
        })
        .snapped_h()
        .ok_or_else(|| "crop key height does not fit below y (use a rung)".to_string())?;
        if let EffectKeyParams::Crop { h: out, .. } = &mut params {
            *out = snapped;
        }
    }
    Ok((time, params))
}

/// Apply the effect-key form: validate, update the key list in one effect
/// replacement, then return to the list with the edited key selected.
pub(crate) fn apply_effect_key_form(app: &mut App, player: &dyn Mpv, form: &FxForm) -> bool {
    let Some(kf) = &form.keyframe else {
        return false;
    };
    let Some(clip) = clip_by_id(&app.project, kf.clip) else {
        app.fail("clip is gone");
        return false;
    };
    let Some(effect) = clip.effects.get(kf.effect) else {
        app.fail("effect is gone");
        return false;
    };
    let kind = effect.kind();
    let origin = effect.origin();
    let duration = clip.duration();
    let (time, params) = match parse_key_fields(kind, form) {
        Ok(v) => v,
        Err(msg) => {
            app.fail(&msg);
            return false;
        }
    };
    let local = grid_time(app.project.fps.as_ref(), time);
    let authored = local + origin;
    if (local < Seconds::from_integer(0) || local >= duration)
        && !kf.existing_at.is_some_and(|old| old == authored)
    {
        app.fail(&format!(
            "{kind} key must stay inside the clip's visible span (0..{} s)",
            format_seconds(&duration)
        ));
        return false;
    }
    // A head extension holds the base before authored 0. Authoring a key
    // there rebases the effect line onto the visible head: the key lands at
    // `local` and the existing keys shift with the line.
    let rebase = authored < Seconds::from_integer(0);
    let target_at = if rebase { local } else { authored };
    let mut effect = clip.effects[kf.effect].clone();
    let mut rows = effect_key_rows(&effect);
    if let Some(old) = kf.existing_at
        && let Ok(i) = rows.binary_search_by(|k| k.at.cmp(&old))
    {
        rows.remove(i);
    }
    if let Err(msg) = set_key_rows(&mut effect, &rows) {
        app.fail(&msg);
        return false;
    }
    if rebase && !effect.rebase_crop_to_head() {
        app.fail(&format!("{kind} key time is out of range"));
        return false;
    }
    let mut rows = effect_key_rows(&effect);
    let key = EffectKeyRow {
        at: target_at,
        ease: kf.ease,
        params,
    };
    match rows.binary_search_by(|k| k.at.cmp(&key.at)) {
        Ok(i) => rows[i] = key.clone(),
        Err(i) => rows.insert(i, key.clone()),
    }
    if let Err(msg) = set_key_rows(&mut effect, &rows) {
        app.fail(&msg);
        return false;
    }
    if let Some(why) = effect.validation_error() {
        app.fail(&format!("{kind} key: {why}"));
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
            .and_then(|c| c.effects.get(kf.effect))
            .and_then(|effect| {
                let rows = effect_key_rows(effect);
                rows.binary_search_by(|k| k.at.cmp(&key.at)).ok()
            })
            .unwrap_or(kf.return_sel);
        app.mode = Mode::EffectKeys(EffectKeysState {
            clip: kf.clip,
            effect: kf.effect,
            sel,
        });
        app.set_message(&format!("{kind} key"));
    }
    applied
}
