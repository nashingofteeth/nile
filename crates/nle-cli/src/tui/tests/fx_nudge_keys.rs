//! Keyboard nudges on effect-key forms and keyframes.

use super::super::keys::crop_keys::open_key_form;
use super::super::keys::handle_key;
use super::fx_nudge::{edit_form, enter, eq_effect, esc, left, right, shift_right, started, tab};
use super::*;
use nle_core::timeline::{Ease, Effect, EqKey, EqParams};

fn keyed_eq_app(tag: &str, keys: Vec<EqKey>) -> (App, FakeMpv) {
    started(
        tag,
        vec![Effect::Eq {
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            temperature: 6500.0,
            tint: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            keys,
            origin: Seconds::from_integer(0),
        }],
    )
}

fn eq_key(at: Seconds, brightness: f64) -> EqKey {
    EqKey::new(
        at,
        Ease::Linear,
        EqParams {
            brightness,
            ..EqParams::default()
        },
    )
}

fn eq_keys(app: &App) -> Vec<EqKey> {
    let Effect::Eq { keys, .. } = eq_effect(app) else {
        panic!("eq effect");
    };
    keys
}

#[test]
fn eq_key_form_nudges_params_live_and_stays_open() {
    let (mut app, fake) = keyed_eq_app(
        "fx-nudge-key-param",
        vec![eq_key(Seconds::from_integer(0), 0.5)],
    );
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    handle_key(&mut app, &fake, enter());
    assert_eq!(edit_form(&app).kind, "eq key");
    handle_key(&mut app, &fake, key('b'));
    assert_eq!(edit_form(&app).focus, 1);
    let base_depth = app.project.depth();

    handle_key(&mut app, &fake, right());
    assert_eq!(eq_keys(&app)[0].brightness, 0.55);
    assert!(matches!(app.mode, Mode::Fx(_)));
    let form = edit_form(&app);
    assert!(form.keyframe.is_some());
    assert_eq!(form.focus, 1, "key form stays open and focused");
    assert_eq!(form.fields[1].previous.as_deref(), Some("0.55"));
    assert_eq!(app.project.depth(), base_depth + 1);

    handle_key(&mut app, &fake, shift_right());
    assert_eq!(eq_keys(&app)[0].brightness, 0.8);
    assert_eq!(app.project.depth(), base_depth + 2);
    handle_key(&mut app, &fake, left());
    assert_eq!(eq_keys(&app)[0].brightness, 0.75);
    assert_eq!(app.project.depth(), base_depth + 3);

    // Enter with no further typed changes closes back to the key list without
    // adding another history entry.
    handle_key(&mut app, &fake, enter());
    assert!(matches!(app.mode, Mode::EffectKeys(_)), "{:?}", app.mode);
    assert_eq!(eq_keys(&app)[0].brightness, 0.75);
    assert_eq!(app.project.depth(), base_depth + 3);
}

#[test]
fn eq_key_form_nudges_time_live_by_frame_and_coarse_second() {
    let (mut app, fake) = keyed_eq_app(
        "fx-nudge-key-time",
        vec![eq_key(Seconds::from_integer(0), 0.5)],
    );
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    handle_key(&mut app, &fake, enter());
    let base_depth = app.project.depth();

    // Leaving the clip is refused and keeps the form open.
    handle_key(&mut app, &fake, left());
    assert_eq!(eq_keys(&app)[0].at, Seconds::from_integer(0));
    assert!(app.message.contains("visible span"), "{}", app.message);
    assert!(matches!(app.mode, Mode::Fx(_)), "{:?}", app.mode);
    assert_eq!(app.project.depth(), base_depth);

    handle_key(&mut app, &fake, right());
    assert_eq!(eq_keys(&app)[0].at, Seconds::new(1, 30));
    assert!(
        matches!(app.mode, Mode::Fx(_)),
        "time nudge keeps form open"
    );
    let form = edit_form(&app);
    let kf = form.keyframe.as_ref().unwrap();
    assert_eq!(kf.existing_at, Some(Seconds::new(1, 30)));
    assert_eq!(form.fields[0].previous.as_deref(), Some("0.033333"));
    assert_eq!(app.project.depth(), base_depth + 1);

    handle_key(&mut app, &fake, shift_right());
    assert_eq!(eq_keys(&app)[0].at, Seconds::new(31, 30));
    assert_eq!(
        edit_form(&app).keyframe.as_ref().unwrap().existing_at,
        Some(Seconds::new(31, 30))
    );
    assert_eq!(app.project.depth(), base_depth + 2);

    handle_key(&mut app, &fake, esc());
    assert!(
        matches!(&app.mode, Mode::EffectKeys(state) if state.sel == 0),
        "{:?}",
        app.mode
    );
    assert_eq!(eq_keys(&app)[0].at, Seconds::new(31, 30));
}

#[test]
fn key_time_nudge_refuses_a_collision_without_changing_anything() {
    let (mut app, fake) = keyed_eq_app(
        "fx-nudge-key-collision",
        vec![
            eq_key(Seconds::from_integer(0), 0.5),
            eq_key(Seconds::from_integer(1), -0.5),
        ],
    );
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    handle_key(&mut app, &fake, enter());
    let base_depth = app.project.depth();
    let before = eq_keys(&app);
    handle_key(&mut app, &fake, shift_right());
    assert_eq!(eq_keys(&app), before);
    assert!(app.message.contains("another eq key"), "{}", app.message);
    assert!(matches!(app.mode, Mode::Fx(_)), "{:?}", app.mode);
    assert_eq!(app.project.depth(), base_depth);
}

#[test]
fn new_key_form_nudges_stage_until_enter() {
    let (mut app, fake) = keyed_eq_app(
        "fx-nudge-new-key",
        vec![eq_key(Seconds::from_integer(0), 0.5)],
    );
    open_key_form(&mut app, 1, 0, None, 0);
    let base_depth = app.project.depth();
    assert_eq!(edit_form(&app).kind, "eq key");
    assert!(
        edit_form(&app)
            .keyframe
            .as_ref()
            .unwrap()
            .existing_at
            .is_none()
    );

    handle_key(&mut app, &fake, right());
    assert_eq!(edit_form(&app).fields[0].value, "1.033333");
    assert_eq!(eq_keys(&app).len(), 1, "new key is staged");
    assert_eq!(app.project.depth(), base_depth);

    handle_key(&mut app, &fake, tab());
    assert_eq!(edit_form(&app).focus, 1);
    handle_key(&mut app, &fake, right());
    assert_eq!(edit_form(&app).fields[1].value, "0.55");
    assert_eq!(eq_keys(&app).len(), 1);
    assert_eq!(app.project.depth(), base_depth);

    handle_key(&mut app, &fake, enter());
    assert!(matches!(app.mode, Mode::EffectKeys(_)), "{:?}", app.mode);
    let keys = eq_keys(&app);
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[1].at, Seconds::new(31, 30));
    assert_eq!(keys[1].brightness, 0.55);
    assert_eq!(app.project.depth(), base_depth + 1);
}

#[test]
fn crop_key_height_nudge_is_not_snapped_back_by_a_blank_enter() {
    let (mut app, fake) = started(
        "fx-nudge-key-crop-height",
        vec![Effect::Crop {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 80.0,
            keys: vec![nle_core::timeline::CropKey::of(
                Seconds::from_integer(0),
                10.0,
                0.0,
                50.0,
                80.0,
                Ease::Linear,
            )],
            origin: Seconds::from_integer(0),
        }],
    );
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    handle_key(&mut app, &fake, enter());
    handle_key(&mut app, &fake, key('h'));
    let base_depth = app.project.depth();
    handle_key(&mut app, &fake, right());
    let Effect::Crop { keys, .. } = eq_effect(&app) else {
        panic!("crop");
    };
    assert_eq!(keys[0].h, 81.0, "nudge steps 1% without mid-nudge snapping");
    assert_eq!(edit_form(&app).fields[4].previous.as_deref(), Some("81"));
    assert_eq!(app.project.depth(), base_depth + 1);

    handle_key(&mut app, &fake, enter());
    assert!(matches!(app.mode, Mode::EffectKeys(_)), "{:?}", app.mode);
    let Effect::Crop { keys, .. } = eq_effect(&app) else {
        panic!("crop");
    };
    assert_eq!(keys[0].h, 81.0, "blank Enter keeps the nudged height");
    assert_eq!(app.project.depth(), base_depth + 1, "no extra history");
}

#[test]
fn new_crop_key_height_nudge_survives_enter() {
    let (mut app, fake) = started(
        "fx-nudge-new-key-crop-height",
        vec![Effect::Crop {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 80.0,
            keys: vec![nle_core::timeline::CropKey::of(
                Seconds::from_integer(0),
                10.0,
                0.0,
                50.0,
                80.0,
                Ease::Linear,
            )],
            origin: Seconds::from_integer(0),
        }],
    );
    open_key_form(&mut app, 1, 0, None, 0);
    let base_depth = app.project.depth();
    handle_key(&mut app, &fake, key('h'));
    assert_eq!(edit_form(&app).focus, 4);
    handle_key(&mut app, &fake, right());
    let field = &edit_form(&app).fields[4];
    assert_eq!(field.value, "81", "staged height is nudged");
    assert!(field.nudged, "nudge origin is tracked");
    assert_eq!(app.project.depth(), base_depth, "new key is staged");

    handle_key(&mut app, &fake, enter());
    assert!(matches!(app.mode, Mode::EffectKeys(_)), "{:?}", app.mode);
    let Effect::Crop { keys, .. } = eq_effect(&app) else {
        panic!("crop");
    };
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[1].h, 81.0, "new key keeps the nudged height");
    assert_eq!(app.project.depth(), base_depth + 1);
}

#[test]
fn crop_key_hint_matches_nudge_exception() {
    let hint = super::super::panels::fx::form_hint("crop key").join(" ");
    assert!(hint.contains("typed height snaps to rungs"), "{hint}");
    assert!(hint.contains("nudged height stays"), "{hint}");
    assert!(!hint.contains("height snaps to the rung list"), "{hint}");
}
