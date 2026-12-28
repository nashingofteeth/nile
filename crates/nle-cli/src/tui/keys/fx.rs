//! The effects panel's keys and forms: one form per effect kind, a sticky
//! scale aspect lock, and the transition menu.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use nle_core::action::{EffectArgs, effect_from_args};
use nle_core::timeline::{Effect, TrackKind, TransitionKind};
use nle_core::{Action, DEFAULT_TRANSITION_FRAMES, EditError, TransitionLen};

use crate::mpv::Mpv;

use super::super::actions::run_action;
use super::super::keys::{do_redo, do_undo};
use super::super::{
    App, FieldKind, FxField, FxForm, FxState, Mode, Nudge, adjustment_under, clamp_fx_sel,
    clip_ending_at, clip_under, fx_state, fx_state_mut, fx_target_by_id, set_fx_form, set_fx_sel,
};

mod nudge;
mod nudge_apply;
mod transition;
#[cfg(test)]
pub(crate) use nudge::{NudgeRequest, ParamUpdate, clean_text, nudge_param};
pub(crate) use nudge_apply::nudge_form;
pub(crate) use transition::{open_transition_form, transition_form_key, transition_target};
/// `x` — open the effects panel on the clip or adjustment layer under the
/// playhead (or ending there, so `xx` works at a cut). A segment starting at
/// the playhead wins over the clip ending there; effects are video filters,
/// so an audio track gets the model's own refusal.
pub(crate) fn open_fx(app: &mut App) {
    let id = clip_under(&app.project, app.playhead, app.active())
        .map(|c| c.id)
        .or_else(|| adjustment_under(&app.project, app.playhead, app.active()).map(|a| a.id))
        .or_else(|| clip_ending_at(&app.project, app.playhead, app.active()).map(|c| c.id));
    let Some(id) = id else {
        app.set_message("move the playhead onto a clip or adjustment layer to see its effects");
        return;
    };
    if app
        .project
        .timeline
        .track(app.active())
        .is_some_and(|t| t.kind != TrackKind::Video)
    {
        app.set_message(&crate::edit_message(&EditError::EffectsNeedVideo));
        return;
    }
    app.mode = Mode::Fx(FxState {
        clip: id,
        sel: 0,
        form: None,
    });
    app.set_message("effects");
}

/// Close the panel. Unlike the pool it hasn't moved the monitor, so there is
/// nothing to reload.
pub(crate) fn close_fx(app: &mut App) {
    app.mode = Mode::Normal;
    app.set_message("timeline");
}

fn fx_field(
    label: &'static str,
    previous: Option<&str>,
    kind: FieldKind,
    key: Option<char>,
    nudge: Option<Nudge>,
) -> FxField {
    FxField {
        label,
        value: String::new(),
        previous: previous.map(str::to_string),
        kind,
        key,
        nudge,
        nudged: false,
    }
}

fn crop_fields() -> Vec<FxField> {
    let pct = |min, max| Some(Nudge::percent(min, max));
    vec![
        fx_field(
            "x %",
            Some("0"),
            FieldKind::Float,
            Some('x'),
            pct(0.0, 100.0),
        ),
        fx_field(
            "y %",
            Some("0"),
            FieldKind::Float,
            Some('y'),
            pct(0.0, 100.0),
        ),
        fx_field(
            "width %",
            None,
            FieldKind::Float,
            Some('w'),
            pct(1.0, 100.0),
        ),
        fx_field(
            "height %",
            None,
            FieldKind::Float,
            Some('h'),
            pct(1.0, 100.0),
        ),
    ]
}

fn scale_fields() -> Vec<FxField> {
    let pct = |min, max| Some(Nudge::percent(min, max));
    vec![
        fx_field(
            "width %",
            Some("100"),
            FieldKind::Float,
            Some('w'),
            pct(1.0, 1000.0),
        ),
        fx_field(
            "height %",
            Some("100"),
            FieldKind::Float,
            Some('h'),
            pct(1.0, 1000.0),
        ),
        // A real field so tab/arrows reach it; `a` jumps here and space
        // toggles it.
        fx_field("aspect lock", None, FieldKind::Toggle, Some('a'), None),
    ]
}

fn offset_fields() -> Vec<FxField> {
    let pct = |min, max| Some(Nudge::percent(min, max));
    vec![
        fx_field(
            "x %",
            Some("0"),
            FieldKind::Float,
            Some('x'),
            pct(-100.0, 100.0),
        ),
        fx_field(
            "y %",
            Some("0"),
            FieldKind::Float,
            Some('y'),
            pct(-100.0, 100.0),
        ),
    ]
}

fn matte_fields() -> Vec<FxField> {
    let pct = |min, max| Some(Nudge::percent(min, max));
    vec![
        fx_field(
            "x %",
            Some("0"),
            FieldKind::Float,
            Some('x'),
            pct(0.0, 100.0),
        ),
        fx_field(
            "y %",
            Some("0"),
            FieldKind::Float,
            Some('y'),
            pct(0.0, 100.0),
        ),
        fx_field(
            "width %",
            None,
            FieldKind::Float,
            Some('w'),
            pct(1.0, 100.0),
        ),
        fx_field(
            "height %",
            None,
            FieldKind::Float,
            Some('h'),
            pct(1.0, 100.0),
        ),
        fx_field(
            "feather %",
            Some("10"),
            FieldKind::Float,
            Some('f'),
            pct(0.0, 100.0),
        ),
    ]
}

fn eq_fields() -> Vec<FxField> {
    let unit = |min, max| Some(Nudge::fixed(0.05, 0.25, min, max));
    vec![
        fx_field(
            "brightness",
            Some("0"),
            FieldKind::Float,
            Some('b'),
            unit(-1.0, 1.0),
        ),
        fx_field(
            "contrast",
            Some("1"),
            FieldKind::Float,
            Some('c'),
            unit(-1000.0, 1000.0),
        ),
        fx_field(
            "saturation",
            Some("1"),
            FieldKind::Float,
            Some('s'),
            unit(0.0, 3.0),
        ),
        fx_field(
            "temperature K",
            Some("6500"),
            FieldKind::Float,
            Some('k'),
            Some(Nudge::fixed(100.0, 1000.0, 1000.0, 40000.0)),
        ),
        fx_field(
            "tint",
            Some("0"),
            FieldKind::Float,
            Some('i'),
            unit(-1.0, 1.0),
        ),
        fx_field(
            "highlights",
            Some("0"),
            FieldKind::Float,
            Some('h'),
            unit(-1.0, 1.0),
        ),
        fx_field(
            "shadows",
            Some("0"),
            FieldKind::Float,
            Some('d'),
            unit(-1.0, 1.0),
        ),
    ]
}

/// The "add" form for an effect kind. Every input starts blank; the neutral
/// value is shown as "was N" beside it and is used if the field is left blank.
/// Each numeric field's first letter is its jump key.
pub(crate) fn form_for(kind: &'static str) -> FxForm {
    let fields = match kind {
        "crop" => crop_fields(),
        "scale" => scale_fields(),
        "offset" => offset_fields(),
        "matte" => matte_fields(),
        "eq" => eq_fields(),
        _ => Vec::new(),
    };
    FxForm {
        kind,
        fields,
        focus: 0,
        editing: None,
        // Scale is aspect-locked by default; the App's sticky preference
        // overrides this when the form is opened.
        lock: kind == "scale",
        aspect: 1.0,
        keyframe: None,
    }
}

/// An "edit" form: same fields, but the inputs start blank and each shows the
/// applied value beside it. A blank field keeps that value on apply.
pub(crate) fn form_for_effect(effect: &Effect, index: usize) -> FxForm {
    let mut form = form_for(effect.kind());
    form.editing = Some(index);
    if let Effect::Scale { w, h, .. } = effect
        && *h > 0.0
    {
        form.aspect = *w / *h;
    }
    let values: Vec<String> = match effect {
        Effect::Crop { x, y, w, h, .. } => {
            [x, y, w, h].into_iter().map(|v| v.to_string()).collect()
        }
        Effect::Scale { w, h, .. } => vec![w.to_string(), h.to_string()],
        Effect::Offset { x, y, .. } => vec![x.to_string(), y.to_string()],
        Effect::Matte {
            x,
            y,
            w,
            h,
            feather,
            ..
        } => vec![
            x.to_string(),
            y.to_string(),
            w.to_string(),
            h.to_string(),
            feather.to_string(),
        ],
        Effect::Eq {
            brightness,
            contrast,
            saturation,
            temperature,
            tint,
            highlights,
            shadows,
            ..
        } => vec![
            brightness.to_string(),
            contrast.to_string(),
            saturation.to_string(),
            temperature.to_string(),
            tint.to_string(),
            highlights.to_string(),
            shadows.to_string(),
        ],
        Effect::ImageMatte { path, .. } | Effect::Lut { path, .. } => vec![path.clone()],
    };
    for (field, previous) in form.fields.iter_mut().zip(values) {
        field.value.clear();
        field.previous = Some(previous);
    }
    form
}

pub(crate) fn open_effect_form(app: &mut App, kind: &'static str) {
    let Some((clip, sel)) = fx_state(app).map(|s| (s.clip, s.sel)) else {
        return;
    };
    // One effect per kind: if this kind is already on the clip, its add key
    // opens that row for editing instead of stacking a duplicate.
    let index = fx_target_by_id(&app.project, clip).and_then(|t| {
        if t.effects.get(sel).is_some_and(|e| e.kind() == kind) {
            Some(sel)
        } else {
            t.effects.iter().position(|e| e.kind() == kind)
        }
    });
    if let Some(index) = index {
        edit_effect_at(app, clip, index);
        return;
    }
    let mut form = form_for(kind);
    if kind == "scale" {
        form.lock = app.fx_scale_lock;
    }
    set_fx_form(app, Some(form));
    app.set_message(&format!("new {kind}"));
}

/// Enter on a listed effect opens it for editing, prefilled with its values.
pub(crate) fn open_edit_form(app: &mut App) {
    let Some((clip, sel)) = fx_state(app).map(|s| (s.clip, s.sel)) else {
        return;
    };
    edit_effect_at(app, clip, sel);
}

/// Open effect `index` of `clip` as an edit form: blank inputs, old values
/// shown beside them.
pub(crate) fn edit_effect_at(app: &mut App, clip: u32, index: usize) {
    let Some(effect) = fx_target_by_id(&app.project, clip)
        .and_then(|t| t.effects.get(index))
        .cloned()
    else {
        app.set_message("no effect to edit");
        return;
    };
    if effect.is_keyed() {
        super::crop_keys::open_effect_keys(app, clip, index);
        return;
    }
    if let Effect::Lut { .. } = effect {
        app.set_message("LUT effects are CLI-only for now — use :effect lut");
        return;
    }
    if let Effect::ImageMatte { .. } = effect {
        app.set_message("image matte effects are CLI-only for now — use :effect image-matte --path FILE [--channel luma|alpha] [--invert]");
        return;
    }
    let kind = effect.kind();
    let mut form = form_for_effect(&effect, index);
    if kind == "scale" {
        form.lock = app.fx_scale_lock;
    }
    set_fx_form(app, Some(form));
    app.set_message(&format!("edit {kind}"));
}

/// Does a typed character belong in the focused field?
pub(crate) fn field_accepts(kind: FieldKind, c: char) -> bool {
    match kind {
        FieldKind::Float => c.is_ascii_digit() || c == '.' || c == '-',
        FieldKind::Path => !c.is_control(),
        FieldKind::Toggle => false,
    }
}

/// Edit the focused field's string; the borrow ends inside so callers can
/// keep touching `app`.
pub(crate) fn fx_edit_field(app: &mut App, f: impl FnOnce(&mut String)) {
    let Some(st) = fx_state_mut(app) else { return };
    let Some(form) = st.form.as_mut() else { return };
    let Some(field) = form.fields.get_mut(form.focus) else {
        return;
    };
    f(&mut field.value);
    field.nudged = false;
}

pub(crate) fn fx_move_focus(app: &mut App, delta: isize) {
    let Some(st) = fx_state_mut(app) else { return };
    let Some(form) = st.form.as_mut() else { return };
    let last = form.fields.len().saturating_sub(1);
    form.focus = form.focus.saturating_add_signed(delta).min(last);
}

/// Focus one field by index (a letter mnemonic).
pub(crate) fn fx_focus(app: &mut App, index: usize) {
    let Some(st) = fx_state_mut(app) else { return };
    let Some(form) = st.form.as_mut() else { return };
    if index < form.fields.len() {
        form.focus = index;
    }
}

/// Toggle the focused boolean field (scale's aspect lock also updates the
/// sticky preference).
pub(crate) fn fx_toggle_lock(app: &mut App) {
    let lock = {
        let Some(st) = fx_state_mut(app) else { return };
        let Some(form) = st.form.as_mut() else { return };
        if form.kind == "scale" {
            form.lock = !form.lock;
            Some(form.lock)
        } else {
            let focus = form.focus;
            let Some(field) = form.fields.get_mut(focus) else {
                return;
            };
            if field.kind != FieldKind::Toggle {
                return;
            }
            let current = field.effective().eq_ignore_ascii_case("true");
            field.value = (!current).to_string();
            field.nudged = false;
            None
        }
    };
    if let Some(lock) = lock {
        app.fx_scale_lock = lock;
    }
}

/// With the scale form's lock on, mirror the field being typed into the other
/// axis using the ratio captured when the form opened.
pub(crate) fn fx_sync_aspect(app: &mut App, edited: usize) {
    let Some(st) = fx_state_mut(app) else { return };
    let Some(form) = st.form.as_mut() else { return };
    if !form.lock || form.kind != "scale" || form.fields.len() < 2 || form.aspect <= 0.0 {
        return;
    }
    if edited >= 2 {
        return; // the lock toggle itself
    }
    let Some(value) = form
        .fields
        .get(edited)
        .and_then(|f| f.value.trim().parse::<f64>().ok())
    else {
        return;
    };
    if value <= 0.0 {
        return;
    }
    let synced = if edited == 0 {
        value / form.aspect
    } else {
        value * form.aspect
    };
    if let Some(other) = form.fields.get_mut(1 - edited) {
        other.value = fmt_percent(synced);
        other.nudged = false;
    }
}

/// A percentage for a mirrored field: two decimals, no trailing zeros.
pub(crate) fn fmt_percent(v: f64) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() {
        "0".to_string()
    } else {
        s.to_string()
    }
}

/// Turn the form's strings into the typed effect and apply it. The values go
/// through `effect_from_args` — the CLI's parser — so the required fields and
/// neutral defaults can't drift between the two front-ends.
pub(crate) fn apply_fx_form(app: &mut App, player: &dyn Mpv) {
    let Some(clip) = fx_state(app).map(|s| s.clip) else {
        return;
    };
    let Some(form) = fx_state(app).and_then(|s| s.form.clone()) else {
        return;
    };
    if form.keyframe.is_some() {
        super::crop_keys::apply_effect_key_form(app, player, &form);
        return;
    }
    let effect = match form_effect(&form) {
        Ok(effect) => effect,
        Err(msg) => {
            app.fail(&msg);
            return;
        }
    };
    // An edit that changes nothing is not a history entry: just close.
    if let Some(i) = form.editing
        && fx_target_by_id(&app.project, clip).and_then(|t| t.effects.get(i)) == Some(&effect)
    {
        set_fx_form(app, None);
        app.mode = Mode::Normal;
        app.set_message("effect unchanged");
        return;
    }
    let applied = run_action(
        app,
        player,
        &Action::AddEffect {
            track: app.active(),
            clip,
            effect,
            index: form.editing,
        },
    );
    // Applying is the end of the gesture: leave the panel, keeping the
    // action's notice ("effect on clip #N"). A refused value never reaches
    // here, so the form stays open only while there is something to fix.
    if applied {
        set_fx_form(app, None);
        app.mode = Mode::Normal;
    }
}

pub(crate) fn form_effect(form: &FxForm) -> Result<Effect, String> {
    let value = |i: usize| form.fields.get(i).map_or("", FxField::effective);
    let opt_float = |i: usize, name: &str| -> Result<Option<f64>, String> {
        let v = value(i);
        if v.is_empty() {
            return Ok(None);
        }
        v.parse()
            .map(Some)
            .map_err(|_| format!("{name} must be a number"))
    };
    let args = match form.kind {
        "crop" => {
            let blank = |i: usize| {
                form.fields
                    .get(i)
                    .is_some_and(|field| field.value.trim().is_empty())
            };
            let x = opt_float(0, "x")?;
            let y = opt_float(1, "y")?;
            let mut w = opt_float(2, "width")?;
            let mut h = opt_float(3, "height")?;
            // A blank field keeps its applied size, but moving x/y past the
            // old edge shrinks the window to the remaining room instead of
            // refusing the most common one-field edit.
            if blank(2)
                && let (Some(x), Some(size)) = (x, w)
                && x + size > 100.0
            {
                w = Some(100.0 - x);
            }
            if blank(3)
                && let (Some(y), Some(size)) = (y, h)
                && y + size > 100.0
            {
                h = Some(100.0 - y);
            }
            EffectArgs {
                x,
                y,
                w,
                h,
                ..Default::default()
            }
        }
        "scale" => EffectArgs {
            w: opt_float(0, "width")?,
            h: opt_float(1, "height")?,
            ..Default::default()
        },
        "offset" => EffectArgs {
            x: opt_float(0, "x")?,
            y: opt_float(1, "y")?,
            ..Default::default()
        },
        "matte" => {
            let blank = |i: usize| {
                form.fields
                    .get(i)
                    .is_some_and(|field| field.value.trim().is_empty())
            };
            let x = opt_float(0, "x")?;
            let y = opt_float(1, "y")?;
            let mut w = opt_float(2, "width")?;
            let mut h = opt_float(3, "height")?;
            if blank(2)
                && let (Some(x), Some(size)) = (x, w)
                && x + size > 100.0
            {
                w = Some(100.0 - x);
            }
            if blank(3)
                && let (Some(y), Some(size)) = (y, h)
                && y + size > 100.0
            {
                h = Some(100.0 - y);
            }
            EffectArgs {
                x,
                y,
                w,
                h,
                feather: opt_float(4, "feather")?,
                ..Default::default()
            }
        }
        "eq" => EffectArgs {
            brightness: opt_float(0, "brightness")?,
            contrast: opt_float(1, "contrast")?,
            saturation: opt_float(2, "saturation")?,
            temperature: opt_float(3, "temperature")?,
            tint: opt_float(4, "tint")?,
            highlights: opt_float(5, "highlights")?,
            shadows: opt_float(6, "shadows")?,
            ..Default::default()
        },
        other => return Err(format!("unknown effect {other:?}")),
    };
    effect_from_args(form.kind, args).map_err(|e| e.to_string())
}

/// Add a cross-dissolve at the playhead (`X`, or `xx` from Normal — the first
/// `x` opens the panel and the second lands here). A count is the length in
/// frames; without one it is 12 frames. Returns whether it landed.
pub(crate) fn add_transition(app: &mut App, player: &dyn Mpv, frames: Option<i64>) -> bool {
    let len = match frames {
        Some(n) => TransitionLen::Frames(n),
        None => TransitionLen::Frames(DEFAULT_TRANSITION_FRAMES),
    };
    run_action(
        app,
        player,
        &Action::Transition {
            track: app.active(),
            at: app.playhead,
            kind: Some(TransitionKind::Dissolve),
            len: Some(len),
        },
    )
}

/// Effects panel keys: list motion, drop/clear, add (structured form), undo.
pub(crate) fn fx_key(app: &mut App, player: &dyn Mpv, key: KeyEvent) {
    if fx_state(app).is_some_and(|st| st.form.is_some()) {
        fx_form_key(app, player, key);
        return;
    }
    let Some((clip, sel)) = fx_state(app).map(|s| (s.clip, s.sel)) else {
        return;
    };
    let Some(target) = fx_target_by_id(&app.project, clip) else {
        // The clip vanished (an undo of the insert that made it): leave.
        close_fx(app);
        return;
    };
    let n = target.effects.len();
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => close_fx(app),
        KeyCode::Char('j') | KeyCode::Down => {
            set_fx_sel(app, (sel + 1).min(n.saturating_sub(1)));
        }
        KeyCode::Char('k') | KeyCode::Up => set_fx_sel(app, sel.saturating_sub(1)),
        // The rows are numbered 1..n: a digit opens that effect directly.
        KeyCode::Char(digit @ '1'..='9') => {
            let row = digit.to_digit(10).unwrap_or(0) as usize;
            if row <= n {
                set_fx_sel(app, row - 1);
                open_edit_form(app);
            } else {
                app.set_message(&format!("no effect #{row}"));
            }
        }
        // Selecting an applied effect opens it for editing (blank keeps the
        // current value); `d`/`D` remain the way to remove.
        KeyCode::Enter => open_edit_form(app),
        // Keyframes live on any effect kind: open the key list from the panel
        // (works for a static effect too, so the first key can be added here).
        KeyCode::Char('K') => {
            if n == 0 {
                app.set_message("no effects to key");
            } else {
                super::crop_keys::open_effect_keys(app, clip, sel.min(n - 1));
            }
        }
        KeyCode::Char('d') => {
            if n == 0 {
                app.set_message("no effects to drop");
                return;
            }
            run_action(
                app,
                player,
                &Action::RemoveEffect {
                    track: app.active(),
                    clip,
                    index: Some(sel.min(n - 1)),
                },
            );
            clamp_fx_sel(app);
        }
        KeyCode::Char('D') => {
            if n == 0 {
                app.set_message("no effects to clear");
                return;
            }
            run_action(
                app,
                player,
                &Action::ClearEffects {
                    track: app.active(),
                    clip,
                },
            );
            set_fx_sel(app, 0);
        }
        // Adding asks for the values in labelled fields instead of leaving a
        // `:effect …` line to complete by hand.
        KeyCode::Char('c') => open_effect_form(app, "crop"),
        KeyCode::Char('s') => open_effect_form(app, "scale"),
        KeyCode::Char('e') => open_effect_form(app, "eq"),
        KeyCode::Char('o') => open_effect_form(app, "offset"),
        KeyCode::Char('m') => open_effect_form(app, "matte"),
        // `xx`: the first `x` opened the panel; the second applies the
        // transition and exits the panel (a failure keeps it open to retry).
        KeyCode::Char('x') => {
            if transition_target(app).is_some() {
                open_transition_form(app, None, None);
            } else if add_transition(app, player, None) {
                app.mode = Mode::Normal;
            }
        }
        KeyCode::Char('u') => {
            do_undo(app, player);
            clamp_fx_sel(app);
        }
        KeyCode::Char('r') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            do_redo(app, player);
            clamp_fx_sel(app);
        }
        _ => {}
    }
}

/// Keys while the add form is open: type into the focused field, tab/enter to
/// move, enter on the last applies, esc cancels.
pub(crate) fn fx_form_key(app: &mut App, player: &dyn Mpv, key: KeyEvent) {
    let Some(form) = fx_state(app).and_then(|s| s.form.clone()) else {
        return;
    };
    match key.code {
        KeyCode::Esc => {
            if let Some(kf) = &form.keyframe {
                let kind = fx_target_by_id(&app.project, kf.clip)
                    .and_then(|t| t.effects.get(kf.effect))
                    .map(Effect::kind)
                    .unwrap_or("effect");
                app.mode = Mode::EffectKeys(crate::tui::state::EffectKeysState {
                    clip: kf.clip,
                    effect: kf.effect,
                    sel: kf.return_sel,
                });
                app.set_message(&format!("{kind} keys"));
            } else {
                set_fx_form(app, None);
                app.set_message("effects");
            }
        }
        KeyCode::Tab | KeyCode::Down => fx_move_focus(app, 1),
        KeyCode::BackTab | KeyCode::Up => fx_move_focus(app, -1),
        KeyCode::Left | KeyCode::Right => nudge_form(app, player, key),
        // Enter is the commit: it validates every field and applies. Only tab
        // (or the arrows) moves between fields.
        KeyCode::Enter => apply_fx_form(app, player),
        KeyCode::Backspace => {
            fx_edit_field(app, |v| {
                v.pop();
            });
            fx_sync_aspect(app, form.focus);
        }
        KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            fx_edit_field(app, String::clear);
        }
        // Space flips the focused toggle (the scale form's lock).
        KeyCode::Char(' ')
            if form
                .fields
                .get(form.focus)
                .is_some_and(|f| f.kind == FieldKind::Toggle) =>
        {
            fx_toggle_lock(app);
        }
        KeyCode::Char(c) => {
            let focused = form.fields.get(form.focus);
            // A focused toggle has no text: its own jump key flips it.
            if focused.is_some_and(|f| f.kind == FieldKind::Toggle)
                && focused.is_some_and(|f| f.key == Some(c.to_ascii_lowercase()))
            {
                fx_toggle_lock(app);
                return;
            }
            // In a numeric form the field labels double as jump keys. A path
            // field must receive every letter as text, so it is exempt.
            if focused.is_some_and(|f| f.kind != FieldKind::Path)
                && let Some(i) = form
                    .fields
                    .iter()
                    .position(|f| f.key == Some(c.to_ascii_lowercase()))
            {
                fx_focus(app, i);
                return;
            }
            if focused.is_some_and(|f| field_accepts(f.kind, c)) {
                fx_edit_field(app, |v| v.push(c));
                fx_sync_aspect(app, form.focus);
            }
        }
        _ => {}
    }
}
