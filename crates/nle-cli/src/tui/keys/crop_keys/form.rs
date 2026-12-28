//! The effect-key add/edit form: fields for the effect kind's parameters,
//! validation, and one `AddEffect` replacement on apply.

use nle_core::Action;
use nle_core::action::{EffectArgs, EffectKeyParams, effect_from_args};
use nle_core::time::{Seconds, format_seconds, grid_time, secs_f64};
use nle_core::timeline::{CropWindow, Ease};

use crate::mpv::Mpv;

use super::super::super::actions::run_action;
use super::super::super::helpers::{clip_location, fx_target_by_id};
use super::super::super::state::{
    EffectKeysState, FieldKind, FxField, FxForm, FxState, KeyframeForm, Nudge,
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
    let Some(target) = fx_target_by_id(&app.project, clip) else {
        return;
    };
    let Some(effect_row) = target.effects.get(effect) else {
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
        Some(Nudge::Time),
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
fn field(
    label: &'static str,
    previous: String,
    kind: FieldKind,
    key: Option<char>,
    nudge: Option<Nudge>,
) -> FxField {
    FxField {
        label,
        value: String::new(),
        previous: Some(previous),
        kind,
        key,
        nudge,
        nudged: false,
    }
}

/// The kind-specific parameter fields for a key form, in canonical order.
fn param_fields(params: &EffectKeyParams) -> Vec<FxField> {
    let pct = |min, max| Some(Nudge::percent(min, max));
    let eq_unit = |min, max| Some(Nudge::fixed(0.05, 0.25, min, max));
    let float = |label, previous: f64, key, nudge| {
        field(
            label,
            format!("{previous}"),
            FieldKind::Float,
            Some(key),
            nudge,
        )
    };
    let mut fields = Vec::new();
    match params {
        EffectKeyParams::Crop { x, y, w, h } => {
            fields.push(float("x %", *x, 'x', pct(0.0, 100.0)));
            fields.push(float("y %", *y, 'y', pct(0.0, 100.0)));
            fields.push(float("width %", *w, 'w', pct(1.0, 100.0)));
            fields.push(float("height %", *h, 'h', pct(1.0, 100.0)));
        }
        EffectKeyParams::Scale { w, h } => {
            fields.push(float("width %", *w, 'w', pct(1.0, 1000.0)));
            fields.push(float("height %", *h, 'h', pct(1.0, 1000.0)));
        }
        EffectKeyParams::Offset { x, y } => {
            fields.push(float("x %", *x, 'x', pct(-100.0, 100.0)));
            fields.push(float("y %", *y, 'y', pct(-100.0, 100.0)));
        }
        EffectKeyParams::Matte {
            x,
            y,
            w,
            h,
            feather,
        } => {
            fields.push(float("x %", *x, 'x', pct(0.0, 100.0)));
            fields.push(float("y %", *y, 'y', pct(0.0, 100.0)));
            fields.push(float("width %", *w, 'w', pct(1.0, 100.0)));
            fields.push(float("height %", *h, 'h', pct(1.0, 100.0)));
            fields.push(float("feather %", *feather, 'f', pct(0.0, 100.0)));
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
            fields.push(float("brightness", *brightness, 'b', eq_unit(-1.0, 1.0)));
            fields.push(float("contrast", *contrast, 'c', eq_unit(-1000.0, 1000.0)));
            fields.push(float("saturation", *saturation, 's', eq_unit(0.0, 3.0)));
            fields.push(float(
                "temperature K",
                *temperature,
                'k',
                Some(Nudge::fixed(100.0, 1000.0, 1000.0, 40000.0)),
            ));
            fields.push(float("tint", *tint, 'i', eq_unit(-1.0, 1.0)));
            fields.push(float("highlights", *highlights, 'h', eq_unit(-1.0, 1.0)));
            fields.push(float("shadows", *shadows, 'd', eq_unit(-1.0, 1.0)));
        }
        EffectKeyParams::ImageMatte {
            path,
            channel,
            invert,
        } => {
            fields.push(field("path", path.clone(), FieldKind::Path, None, None));
            fields.push(field(
                "channel",
                channel.as_str().to_string(),
                FieldKind::Path,
                None,
                None,
            ));
            fields.push(field(
                "invert",
                invert.to_string(),
                FieldKind::Toggle,
                Some('i'),
                None,
            ));
        }
        EffectKeyParams::Lut { path } => {
            fields.push(field("path", path.clone(), FieldKind::Path, None, None));
        }
    }
    fields
}

fn key_form_kind(kind: &str) -> &'static str {
    match kind {
        "crop" => "crop key",
        "scale" => "scale key",
        "offset" => "offset key",
        "matte" => "matte key",
        "eq" => "eq key",
        "image-matte" => "image-matte key",
        "lut" => "lut key",
        _ => "effect key",
    }
}

/// Parse the effect-key form: time plus the kind's own parameters, validated
/// through the shared CLI parser so both front-ends agree on bounds/defaults.
fn parse_key_fields(
    kind: &str,
    form: &FxForm,
    snap_crop_height: bool,
) -> Result<(f64, EffectKeyParams), String> {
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
        "matte" => EffectArgs {
            x: Some(parse(1, "matte x")?),
            y: Some(parse(2, "matte y")?),
            w: Some(parse(3, "matte width")?),
            h: Some(parse(4, "matte height")?),
            feather: Some(parse(5, "matte feather")?),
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
        "image-matte" => {
            let invert = match value(3).trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" | "on" => true,
                "false" | "0" | "no" | "off" | "" => false,
                other => {
                    return Err(format!("invert must be true or false (got {other:?})"));
                }
            };
            EffectArgs {
                path: Some(value(1).to_string()),
                channel: Some(value(2).to_string()),
                invert: Some(invert),
                ..Default::default()
            }
        }
        "lut" => EffectArgs {
            path: Some(value(1).to_string()),
            ..Default::default()
        },
        other => return Err(format!("unknown effect {other:?}")),
    };
    let effect = effect_from_args(kind, args).map_err(|e| e.to_string())?;
    let mut params = EffectKeyParams::from_effect(&effect);
    if snap_crop_height && let EffectKeyParams::Crop { y, h, .. } = &params {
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
    let Some(target) = fx_target_by_id(&app.project, kf.clip) else {
        app.fail("clip is gone");
        return false;
    };
    let Some(effect) = target.effects.get(kf.effect) else {
        app.fail("effect is gone");
        return false;
    };
    let kind = effect.kind();
    let origin = effect.origin();
    let duration = target.duration;
    // A blank existing form or a staged nudge keeps the nudged crop-key
    // height; explicit typed geometry (or a new key without a height nudge)
    // still snaps to the authoring rungs.
    let crop_height_nudged = kind == "crop" && form.fields.get(4).is_some_and(|f| f.nudged);
    let crop_typed = kind == "crop"
        && [1, 2, 3, 4].into_iter().any(|i| {
            form.fields
                .get(i)
                .is_some_and(|f| !f.nudged && !f.value.trim().is_empty())
        });
    let snap_crop_height = !crop_height_nudged && (kf.existing_at.is_none() || crop_typed);
    let (time, params) = match parse_key_fields(kind, form, snap_crop_height) {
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
    let mut effect = target.effects[kf.effect].clone();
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
        let sel = fx_target_by_id(&app.project, kf.clip)
            .and_then(|t| t.effects.get(kf.effect))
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
