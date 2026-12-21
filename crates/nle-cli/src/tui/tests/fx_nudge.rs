//! Keyboard nudging of effect and effect-key form values.

use super::super::keys::fx::{NudgeRequest, ParamUpdate, clean_text, nudge_param};
use super::super::keys::handle_key;
use super::*;
use nle_core::timeline::{Ease, Effect, LutKey, LutParams};

pub(super) fn enter() -> KeyEvent {
    KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)
}
pub(super) fn esc() -> KeyEvent {
    KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)
}
pub(super) fn tab() -> KeyEvent {
    KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)
}
pub(super) fn left() -> KeyEvent {
    KeyEvent::new(KeyCode::Left, KeyModifiers::NONE)
}
pub(super) fn right() -> KeyEvent {
    KeyEvent::new(KeyCode::Right, KeyModifiers::NONE)
}
fn right_with(modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(KeyCode::Right, modifiers)
}
fn left_with(modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(KeyCode::Left, modifiers)
}
pub(super) fn shift_right() -> KeyEvent {
    right_with(KeyModifiers::SHIFT)
}
fn ctrl_right() -> KeyEvent {
    right_with(KeyModifiers::CONTROL)
}
fn ctrl_left() -> KeyEvent {
    left_with(KeyModifiers::CONTROL)
}
fn ctrl_r() -> KeyEvent {
    KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL)
}

pub(super) fn started(tag: &str, effects: Vec<Effect>) -> (App, FakeMpv) {
    let mut app = App::new(asset_project(), temp_project_path(tag));
    app.loaded = true;
    app.playhead = 1.0;
    set_effects(&mut app, 1, effects);
    (app, FakeMpv::new())
}

pub(super) fn edit_form(app: &App) -> &FxForm {
    fx_state(app)
        .and_then(|st| st.form.as_ref())
        .expect("effect form")
}

pub(super) fn eq_effect(app: &App) -> Effect {
    clip_of(&app.project, 1).effects[0].clone()
}

#[test]
fn pure_nudges_format_and_clamp_every_field_family() {
    macro_rules! nudge {
        ($kind:expr, $rel:expr, $base:expr, $delta:expr, $spec:expr, $current:expr, $lock:expr, $aspect:expr) => {
            nudge_param(NudgeRequest {
                kind: $kind,
                rel: $rel,
                base: $base,
                delta: $delta,
                spec: $spec,
                current: $current,
                lock: $lock,
                aspect: $aspect,
            })
        };
    }
    assert_eq!(clean_text(0.1 + 0.05), "0.15");
    assert_eq!(clean_text(-0.0), "0");

    let crop = |rel, base, delta, current: [f64; 4]| {
        nudge!(
            "crop",
            rel,
            base,
            delta,
            Nudge::percent(0.0, 100.0),
            &current,
            false,
            1.0
        )
    };
    assert_eq!(
        crop(0, 19.0, 10.0, [0.0, 0.0, 80.0, 100.0]),
        vec![ParamUpdate {
            rel: 0,
            value: 20.0,
            text: "20".into()
        }]
    );
    assert_eq!(
        crop(2, 10.0, -10.0, [90.0, 0.0, 10.0, 100.0]),
        vec![ParamUpdate {
            rel: 2,
            value: 1.0,
            text: "1".into()
        }]
    );

    let locked_w = nudge!(
        "scale",
        0,
        50.0,
        1.0,
        Nudge::percent(1.0, 1000.0),
        &[50.0, 25.0],
        true,
        2.0
    );
    assert_eq!(
        locked_w,
        vec![
            ParamUpdate {
                rel: 0,
                value: 51.0,
                text: "51".into()
            },
            ParamUpdate {
                rel: 1,
                value: 25.5,
                text: "25.5".into()
            }
        ]
    );
    let locked_h = nudge!(
        "scale",
        1,
        25.0,
        10.0,
        Nudge::percent(1.0, 1000.0),
        &[50.0, 25.0],
        true,
        2.0
    );
    assert_eq!(
        locked_h,
        vec![
            ParamUpdate {
                rel: 0,
                value: 70.0,
                text: "70".into()
            },
            ParamUpdate {
                rel: 1,
                value: 35.0,
                text: "35".into()
            }
        ]
    );
    let unlocked = nudge!(
        "scale",
        0,
        50.0,
        10.0,
        Nudge::percent(1.0, 1000.0),
        &[50.0, 25.0],
        false,
        2.0
    );
    assert_eq!(
        unlocked,
        vec![ParamUpdate {
            rel: 0,
            value: 60.0,
            text: "60".into()
        }]
    );

    let offset = nudge!(
        "offset",
        0,
        95.0,
        10.0,
        Nudge::percent(-100.0, 100.0),
        &[95.0, 0.0],
        false,
        1.0
    );
    assert_eq!(
        offset,
        vec![ParamUpdate {
            rel: 0,
            value: 100.0,
            text: "100".into()
        }]
    );

    let eq_current = [0.95, 1.0, 0.05, 39000.0, 0.0, 0.0, 0.0];
    let bright = nudge!(
        "eq",
        0,
        0.95,
        0.25,
        Nudge::fixed(0.05, 0.25, -1.0, 1.0),
        &eq_current,
        false,
        1.0
    );
    assert_eq!(
        bright,
        vec![ParamUpdate {
            rel: 0,
            value: 1.0,
            text: "1".into()
        }]
    );
    let temp = nudge!(
        "eq",
        3,
        39000.0,
        1000.0,
        Nudge::fixed(100.0, 1000.0, 1000.0, 40000.0),
        &eq_current,
        false,
        1.0
    );
    assert_eq!(
        temp,
        vec![ParamUpdate {
            rel: 3,
            value: 40000.0,
            text: "40000".into()
        }]
    );
    let sat = nudge!(
        "eq",
        2,
        0.05,
        -0.25,
        Nudge::fixed(0.05, 0.25, 0.0, 3.0),
        &eq_current,
        false,
        1.0
    );
    assert_eq!(
        sat,
        vec![ParamUpdate {
            rel: 2,
            value: 0.0,
            text: "0".into()
        }]
    );
}

#[test]
fn eq_edit_form_nudges_live_one_undo_per_press_and_esc_keeps_changes() {
    let (mut app, fake) = started("fx-nudge-eq", vec![Effect::eq(0.0, 1.0, 1.0)]);
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    let base_depth = app.project.depth();

    handle_key(&mut app, &fake, right());
    assert_eq!(
        eq_effect(&app),
        Effect::eq(0.05, 1.0, 1.0),
        "right nudges live"
    );
    let form = edit_form(&app);
    assert_eq!(form.editing, Some(0));
    assert_eq!(form.focus, 0, "focus stays put");
    assert_eq!(form.fields[0].value, "", "live edit form keeps blank input");
    assert_eq!(form.fields[0].previous.as_deref(), Some("0.05"));
    assert_eq!(app.project.depth(), base_depth + 1, "one undo entry");
    assert!(app.message.contains("edit eq on clip"), "{}", app.message);

    handle_key(&mut app, &fake, right());
    assert_eq!(eq_effect(&app), Effect::eq(0.1, 1.0, 1.0));
    assert_eq!(app.project.depth(), base_depth + 2);

    handle_key(&mut app, &fake, ctrl_right());
    assert_eq!(
        eq_effect(&app),
        Effect::eq(0.35, 1.0, 1.0),
        "ctrl+right uses the coarse step"
    );
    assert_eq!(app.project.depth(), base_depth + 3);

    handle_key(&mut app, &fake, left());
    assert_eq!(eq_effect(&app), Effect::eq(0.3, 1.0, 1.0));
    assert_eq!(app.project.depth(), base_depth + 4);

    handle_key(&mut app, &fake, key('k'));
    assert_eq!(edit_form(&app).focus, 3, "jump to temperature");
    handle_key(&mut app, &fake, right());
    let Effect::Eq { temperature, .. } = eq_effect(&app) else {
        panic!("eq");
    };
    assert_eq!(temperature, 6600.0, "100 K small step");
    handle_key(&mut app, &fake, ctrl_right());
    let Effect::Eq { temperature, .. } = eq_effect(&app) else {
        panic!("eq");
    };
    assert_eq!(temperature, 7600.0, "1000 K coarse step");
    handle_key(&mut app, &fake, ctrl_left());
    let Effect::Eq { temperature, .. } = eq_effect(&app) else {
        panic!("eq");
    };
    assert_eq!(temperature, 6600.0);
    assert_eq!(app.project.depth(), base_depth + 7);

    // Esc closes the form without reverting the live edits.
    handle_key(&mut app, &fake, esc());
    assert!(matches!(app.mode, Mode::Fx(_)), "{:?}", app.mode);
    assert!(fx_state(&app).unwrap().form.is_none());
    let Effect::Eq { temperature, .. } = eq_effect(&app) else {
        panic!("eq");
    };
    assert_eq!(temperature, 6600.0);
    // One undo steps back the last live nudge only.
    handle_key(&mut app, &fake, key('u'));
    let Effect::Eq { temperature, .. } = eq_effect(&app) else {
        panic!("eq");
    };
    assert_eq!(temperature, 7600.0);
    assert_eq!(app.project.depth(), base_depth + 6);
}

#[test]
fn nudging_at_a_bound_changes_nothing_and_records_no_history() {
    let (mut app, fake) = started("fx-nudge-bound", vec![Effect::eq(1.0, 1.0, 1.0)]);
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    let base_depth = app.project.depth();
    let before = eq_effect(&app);

    handle_key(&mut app, &fake, right());
    assert_eq!(eq_effect(&app), before, "brightness clamps at 1");
    assert_eq!(app.project.depth(), base_depth, "no-op adds no history");
    assert!(
        edit_form(&app).editing.is_some(),
        "the form stays open at a bound"
    );
    assert!(app.message.contains("unchanged"), "{}", app.message);

    handle_key(&mut app, &fake, key('k'));
    let Effect::Eq {
        mut temperature, ..
    } = eq_effect(&app)
    else {
        panic!("eq");
    };
    assert_eq!(temperature, 6500.0);
    for _ in 0..40 {
        handle_key(&mut app, &fake, ctrl_right());
    }
    let Effect::Eq {
        temperature: clamped,
        ..
    } = eq_effect(&app)
    else {
        panic!("eq");
    };
    assert_eq!(clamped, 40000.0);
    temperature = clamped;
    let depth = app.project.depth();
    handle_key(&mut app, &fake, ctrl_right());
    let Effect::Eq {
        temperature: again, ..
    } = eq_effect(&app)
    else {
        panic!("eq");
    };
    assert_eq!(again, temperature, "temperature clamps at 40000");
    assert_eq!(app.project.depth(), depth, "bound press records no history");
}

#[test]
fn scale_form_nudges_with_aspect_lock_and_clamps() {
    let (mut app, fake) = started("fx-nudge-scale", vec![Effect::scale(50.0, 25.0)]);
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    let base_depth = app.project.depth();

    handle_key(&mut app, &fake, right());
    assert_eq!(
        eq_effect(&app),
        Effect::scale(51.0, 25.5),
        "2:1 lock mirrors height"
    );
    let form = edit_form(&app);
    assert_eq!(form.focus, 0);
    assert_eq!(form.fields[0].previous.as_deref(), Some("51"));
    assert_eq!(form.fields[1].previous.as_deref(), Some("25.5"));
    assert_eq!(app.project.depth(), base_depth + 1);

    handle_key(&mut app, &fake, shift_right());
    assert_eq!(eq_effect(&app), Effect::scale(61.0, 30.5));
    assert_eq!(app.project.depth(), base_depth + 2);

    // Unlock and confirm the axes separate again.
    handle_key(&mut app, &fake, key('a'));
    assert_eq!(edit_form(&app).focus, 2, "a focuses the lock toggle");
    handle_key(&mut app, &fake, key(' '));
    assert!(!edit_form(&app).lock);
    handle_key(&mut app, &fake, key('w'));
    handle_key(&mut app, &fake, right());
    assert_eq!(eq_effect(&app), Effect::scale(62.0, 30.5));
    assert_eq!(app.project.depth(), base_depth + 3);
}

#[test]
fn scale_nudge_clamps_at_the_model_bound() {
    let (mut app, fake) = started("fx-nudge-scale-max", vec![Effect::scale(1000.0, 500.0)]);
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    let base_depth = app.project.depth();
    let before = eq_effect(&app);
    handle_key(&mut app, &fake, right());
    assert_eq!(eq_effect(&app), before);
    assert_eq!(app.project.depth(), base_depth);
    assert!(edit_form(&app).editing.is_some());
}

#[test]
fn crop_form_nudges_clamp_against_its_window_siblings() {
    let (mut app, fake) = started(
        "fx-nudge-crop",
        vec![Effect::Crop {
            x: 10.0,
            y: 0.0,
            w: 80.0,
            h: 100.0,
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        }],
    );
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    let base_depth = app.project.depth();

    handle_key(&mut app, &fake, right());
    let Effect::Crop { x, .. } = eq_effect(&app) else {
        panic!("crop");
    };
    assert_eq!(x, 11.0);
    handle_key(&mut app, &fake, shift_right());
    let Effect::Crop { x, .. } = eq_effect(&app) else {
        panic!("crop");
    };
    assert_eq!(x, 20.0, "x clamps to 100 - width");
    let depth = app.project.depth();
    assert_eq!(depth, base_depth + 2);
    handle_key(&mut app, &fake, right());
    let Effect::Crop { x, .. } = eq_effect(&app) else {
        panic!("crop");
    };
    assert_eq!(x, 20.0);
    assert_eq!(app.project.depth(), depth, "bound press is a no-op");

    handle_key(&mut app, &fake, key('w'));
    handle_key(&mut app, &fake, left());
    let Effect::Crop { w, .. } = eq_effect(&app) else {
        panic!("crop");
    };
    assert_eq!(w, 79.0);
    handle_key(&mut app, &fake, right());
    handle_key(&mut app, &fake, right());
    let Effect::Crop { w, .. } = eq_effect(&app) else {
        panic!("crop");
    };
    assert_eq!(w, 80.0, "width clamps to 100 - x");
}

#[test]
fn offset_form_nudges_and_clamps_to_off_screen() {
    let (mut app, fake) = started("fx-nudge-offset", vec![Effect::offset(0.0, 0.0)]);
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    let base_depth = app.project.depth();
    handle_key(&mut app, &fake, shift_right());
    assert_eq!(eq_effect(&app), Effect::offset(10.0, 0.0));
    handle_key(&mut app, &fake, key('y'));
    handle_key(&mut app, &fake, right());
    assert_eq!(eq_effect(&app), Effect::offset(10.0, 1.0));
    assert_eq!(app.project.depth(), base_depth + 2);
    for _ in 0..12 {
        handle_key(&mut app, &fake, ctrl_right());
    }
    let Effect::Offset { y, .. } = eq_effect(&app) else {
        panic!("offset");
    };
    assert_eq!(y, 100.0, "offset clamps at +100");
    let depth = app.project.depth();
    handle_key(&mut app, &fake, right());
    let Effect::Offset { y, .. } = eq_effect(&app) else {
        panic!("offset");
    };
    assert_eq!(y, 100.0);
    assert_eq!(app.project.depth(), depth, "bound press records no history");
}

#[test]
fn new_effect_form_nudges_stage_values_until_enter() {
    let mut app = App::new(asset_project(), temp_project_path("fx-nudge-new"));
    app.loaded = true;
    app.playhead = 1.0;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, key('e'));
    let base_depth = app.project.depth();
    assert!(clip_of(&app.project, 1).effects.is_empty());

    handle_key(&mut app, &fake, right());
    assert_eq!(edit_form(&app).fields[0].value, "0.05");
    assert!(
        clip_of(&app.project, 1).effects.is_empty(),
        "new form does not apply live"
    );
    assert_eq!(
        app.project.depth(),
        base_depth,
        "staged nudge is not history"
    );

    handle_key(&mut app, &fake, tab());
    assert_eq!(edit_form(&app).focus, 1);
    handle_key(&mut app, &fake, right());
    assert_eq!(edit_form(&app).fields[1].value, "1.05");
    handle_key(&mut app, &fake, enter());
    assert!(matches!(app.mode, Mode::Normal), "{:?}", app.mode);
    assert_eq!(
        clip_of(&app.project, 1).effects,
        vec![Effect::eq(0.05, 1.05, 1.0)]
    );
    assert_eq!(app.project.depth(), base_depth + 1, "Enter is one edit");
}

#[test]
fn new_effect_form_blank_crop_width_nudges_from_its_default() {
    let mut app = App::new(asset_project(), temp_project_path("fx-nudge-new-crop"));
    app.loaded = true;
    app.playhead = 1.0;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, key('c'));
    handle_key(&mut app, &fake, key('w'));
    assert_eq!(edit_form(&app).focus, 2);
    handle_key(&mut app, &fake, left());
    assert_eq!(edit_form(&app).fields[2].value, "99");
    assert!(clip_of(&app.project, 1).effects.is_empty());
    handle_key(&mut app, &fake, enter());
    assert_eq!(
        clip_of(&app.project, 1).effects,
        vec![Effect::Crop {
            x: 0.0,
            y: 0.0,
            w: 99.0,
            h: 100.0,
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        }]
    );
}

#[test]
fn new_scale_form_stages_locked_axis_nudges() {
    let mut app = App::new(asset_project(), temp_project_path("fx-nudge-new-scale"));
    app.loaded = true;
    app.playhead = 1.0;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, key('s'));
    handle_key(&mut app, &fake, right());
    let form = edit_form(&app);
    assert_eq!(form.fields[0].value, "101");
    assert_eq!(form.fields[1].value, "101", "new scale locks 1:1");
    assert!(clip_of(&app.project, 1).effects.is_empty());
    handle_key(&mut app, &fake, enter());
    assert_eq!(
        clip_of(&app.project, 1).effects,
        vec![Effect::scale(101.0, 101.0)]
    );
}

#[test]
fn toggle_and_path_fields_ignore_left_right() {
    let (mut app, fake) = started("fx-nudge-toggle", vec![Effect::scale(50.0, 50.0)]);
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    handle_key(&mut app, &fake, key('a'));
    assert_eq!(edit_form(&app).focus, 2, "aspect toggle focused");
    let base_depth = app.project.depth();
    let before = eq_effect(&app);
    handle_key(&mut app, &fake, left());
    handle_key(&mut app, &fake, right());
    assert!(edit_form(&app).lock, "toggle ignores left/right");
    assert_eq!(edit_form(&app).focus, 2);
    assert_eq!(eq_effect(&app), before);
    assert_eq!(app.project.depth(), base_depth);

    let (mut app, fake) = started(
        "fx-nudge-path",
        vec![Effect::Lut {
            path: "/luts/a.cube".into(),
            keys: vec![LutKey::new(
                Seconds::from_integer(0),
                Ease::Linear,
                LutParams {
                    path: "/luts/a.cube".into(),
                },
            )],
            origin: Seconds::from_integer(0),
        }],
    );
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    handle_key(&mut app, &fake, enter());
    assert!(matches!(app.mode, Mode::Fx(_)), "{:?}", app.mode);
    handle_key(&mut app, &fake, tab());
    let form = edit_form(&app);
    assert_eq!(form.focus, 1, "path field focused");
    assert_eq!(form.fields[1].kind, FieldKind::Path);
    let base_depth = app.project.depth();
    let before = eq_effect(&app);
    handle_key(&mut app, &fake, left());
    handle_key(&mut app, &fake, right());
    assert_eq!(edit_form(&app).fields[1].value, "");
    assert_eq!(eq_effect(&app), before);
    assert_eq!(app.project.depth(), base_depth);
}

#[test]
fn existing_form_applies_a_typed_field_with_live_nudges_on_enter() {
    let (mut app, fake) = started("fx-nudge-then-type", vec![Effect::eq(0.0, 1.0, 1.0)]);
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    let base_depth = app.project.depth();
    handle_key(&mut app, &fake, right());
    assert_eq!(eq_effect(&app), Effect::eq(0.05, 1.0, 1.0));
    handle_key(&mut app, &fake, key('c'));
    for c in "1.5".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    assert_eq!(
        eq_effect(&app),
        Effect::eq(0.05, 1.0, 1.0),
        "typed text stays staged"
    );
    handle_key(&mut app, &fake, enter());
    assert!(matches!(app.mode, Mode::Normal), "{:?}", app.mode);
    assert_eq!(eq_effect(&app), Effect::eq(0.05, 1.5, 1.0));
    assert_eq!(
        app.project.depth(),
        base_depth + 2,
        "live nudge and Enter are separate undo entries"
    );
}

#[test]
fn form_hints_show_nudge_keys_and_esc_closes() {
    let (mut app, fake) = started("fx-nudge-hints", vec![Effect::eq(0.0, 1.0, 1.0)]);
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    let hints = super::super::panels::hints_for(&app).join("\n");
    assert!(hints.contains("←/→ nudge"), "{hints}");
    assert!(hints.contains("shift/ctrl coarse"), "{hints}");
    assert!(hints.contains("esc closes"), "{hints}");
}

#[test]
fn negative_typed_value_nudges_from_the_typed_number() {
    let (mut app, fake) = started("fx-nudge-negative", vec![Effect::offset(0.0, 0.0)]);
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    let base_depth = app.project.depth();
    for c in "-20".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    assert_eq!(edit_form(&app).fields[0].value, "-20");
    handle_key(&mut app, &fake, right());
    assert_eq!(eq_effect(&app), Effect::offset(-19.0, 0.0));
    assert_eq!(edit_form(&app).fields[0].previous.as_deref(), Some("-19"));
    assert_eq!(app.project.depth(), base_depth + 1);
}

#[test]
fn live_nudge_redo_replays_the_press_after_undo() {
    let (mut app, fake) = started("fx-nudge-redo", vec![Effect::eq(0.0, 1.0, 1.0)]);
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    handle_key(&mut app, &fake, right());
    assert_eq!(eq_effect(&app), Effect::eq(0.05, 1.0, 1.0));
    handle_key(&mut app, &fake, esc());
    handle_key(&mut app, &fake, key('u'));
    assert_eq!(eq_effect(&app), Effect::eq(0.0, 1.0, 1.0));
    handle_key(&mut app, &fake, ctrl_r());
    assert_eq!(eq_effect(&app), Effect::eq(0.05, 1.0, 1.0));
    assert_eq!(app.project.depth(), 1);
}
