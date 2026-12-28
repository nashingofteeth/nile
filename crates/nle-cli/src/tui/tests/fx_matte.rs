//! Matte effect form: fields, defaults, staged nudge and apply.

use super::super::keys::handle_key;
use super::*;
use nle_core::timeline::{Ease, Effect, ImageMatteKey, ImageMatteParams};

#[test]
fn effects_panel_matte_form_opens_and_stages_feather_nudge() {
    let fake = FakeMpv::new();
    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    let right = KeyEvent::new(KeyCode::Right, KeyModifiers::NONE);
    let mut app = App::new(asset_project(), temp_project_path("fx-matte"));
    app.loaded = true;
    app.playhead = 1.0;
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, key('m'));
    {
        let form = fx_state(&app).unwrap().form.as_ref().expect("matte form");
        assert_eq!(form.kind, "matte");
        let fields: Vec<(&str, Option<&str>, Option<char>)> = form
            .fields
            .iter()
            .map(|f| (f.label, f.previous.as_deref(), f.key))
            .collect();
        assert_eq!(
            fields,
            vec![
                ("x %", Some("0"), Some('x')),
                ("y %", Some("0"), Some('y')),
                ("width %", None, Some('w')),
                ("height %", None, Some('h')),
                ("feather %", Some("10"), Some('f')),
            ]
        );
    }
    handle_key(&mut app, &fake, key('f'));
    handle_key(&mut app, &fake, right);
    assert!(
        clip_of(&app.project, 1).effects.is_empty(),
        "a new form stages nudges until Enter"
    );
    handle_key(&mut app, &fake, enter);
    assert!(matches!(app.mode, Mode::Normal));
    assert_eq!(
        clip_of(&app.project, 1).effects,
        vec![Effect::matte(0.0, 0.0, 100.0, 100.0, 11.0)]
    );
}

#[test]
fn new_matte_form_stages_x_and_y_and_shrinks_blank_size() {
    let fake = FakeMpv::new();
    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    let right = KeyEvent::new(KeyCode::Right, KeyModifiers::NONE);
    let mut app = App::new(asset_project(), temp_project_path("fx-matte-xy"));
    app.loaded = true;
    app.playhead = 1.0;
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, key('m'));
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, right);
    handle_key(&mut app, &fake, right);
    handle_key(&mut app, &fake, key('y'));
    handle_key(&mut app, &fake, right);
    {
        let form = fx_state(&app).unwrap().form.as_ref().expect("matte form");
        assert_eq!(form.fields[0].value, "2", "x staged over two presses");
        assert_eq!(form.fields[1].value, "1", "y staged");
        assert_eq!(form.fields[2].value, "", "width stays blank");
        assert_eq!(form.fields[3].value, "", "height stays blank");
    }
    assert!(clip_of(&app.project, 1).effects.is_empty());
    handle_key(&mut app, &fake, enter);
    assert_eq!(
        clip_of(&app.project, 1).effects,
        vec![Effect::matte(2.0, 1.0, 98.0, 99.0, 10.0)]
    );
}

#[test]
fn existing_matte_nudges_live_clamps_and_blank_enter_keeps() {
    let fake = FakeMpv::new();
    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    let right = KeyEvent::new(KeyCode::Right, KeyModifiers::NONE);
    let left = KeyEvent::new(KeyCode::Left, KeyModifiers::NONE);
    let mut app = App::new(asset_project(), temp_project_path("fx-matte-live"));
    app.loaded = true;
    app.playhead = 1.0;
    set_effects(
        &mut app,
        1,
        vec![Effect::matte(50.0, 50.0, 50.0, 50.0, 10.0)],
    );
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter);
    assert_eq!(
        fx_state(&app).and_then(|s| s.form.as_ref()).map(|f| f.kind),
        Some("matte")
    );
    let depth = app.project.depth();
    handle_key(&mut app, &fake, right);
    assert_eq!(
        clip_of(&app.project, 1).effects,
        vec![Effect::matte(50.0, 50.0, 50.0, 50.0, 10.0)],
        "x clamps at the sibling width bound"
    );
    assert_eq!(app.project.depth(), depth, "no history entry at a bound");
    handle_key(&mut app, &fake, left);
    assert_eq!(
        clip_of(&app.project, 1).effects,
        vec![Effect::matte(49.0, 50.0, 50.0, 50.0, 10.0)],
        "a live nudge applies through the catalog"
    );
    assert_eq!(app.project.depth(), depth + 1, "one undo entry");
    handle_key(&mut app, &fake, enter);
    assert!(matches!(app.mode, Mode::Normal));
    assert_eq!(
        clip_of(&app.project, 1).effects,
        vec![Effect::matte(49.0, 50.0, 50.0, 50.0, 10.0)],
        "blank Enter keeps the applied values"
    );
    assert_eq!(app.project.depth(), depth + 1);
}

#[test]
fn matte_key_list_adds_and_edits_a_keyframe() {
    let fake = FakeMpv::new();
    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    let mut app = App::new(asset_project(), temp_project_path("fx-matte-key"));
    app.loaded = true;
    app.playhead = 1.0;
    set_effects(
        &mut app,
        1,
        vec![Effect::matte(0.0, 0.0, 100.0, 100.0, 10.0)],
    );
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, key('K'));
    assert!(matches!(app.mode, Mode::EffectKeys(_)), "{:?}", app.mode);
    handle_key(&mut app, &fake, key('a'));
    let Effect::Matte { keys, .. } = &clip_of(&app.project, 1).effects[0] else {
        panic!("matte");
    };
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].feather, 10.0);
    handle_key(&mut app, &fake, enter);
    let form = fx_state(&app)
        .unwrap()
        .form
        .as_ref()
        .expect("matte key form");
    assert_eq!(form.kind, "matte key");
    let labels: Vec<&str> = form.fields.iter().map(|f| f.label).collect();
    assert_eq!(
        labels,
        vec!["time s", "x %", "y %", "width %", "height %", "feather %"]
    );
}

#[test]
fn image_matte_is_listed_cli_only_and_key_rows_edit_their_options() {
    let fake = FakeMpv::new();
    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    let mut app = App::new(asset_project(), temp_project_path("fx-image-matte"));
    app.loaded = true;
    app.playhead = 1.0;
    set_effects(&mut app, 1, vec![Effect::image_matte("mask.png".into())]);
    handle_key(&mut app, &fake, key('x'));
    use super::super::panels::fx::render_fx;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut term = Terminal::new(TestBackend::new(80, 10)).unwrap();
    term.draw(|f| render_fx(f, f.area(), &app)).unwrap();
    let buf = term.backend().buffer();
    let shown: String = (0..10u16)
        .map(|y| (0..80u16).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        shown.contains("image-matte") && shown.contains("mask.png"),
        "{shown}"
    );
    handle_key(&mut app, &fake, enter);
    assert!(app.message.contains("CLI-only"), "{}", app.message);
    assert!(matches!(app.mode, Mode::Fx(_)));

    set_effects(
        &mut app,
        1,
        vec![Effect::ImageMatte {
            path: "mask.png".into(),
            channel: nle_core::timeline::ImageMatteChannel::Luma,
            invert: false,
            keys: vec![ImageMatteKey::new(
                Seconds::from_integer(1),
                Ease::Linear,
                ImageMatteParams {
                    path: "mask.png".into(),
                    channel: nle_core::timeline::ImageMatteChannel::Alpha,
                    invert: true,
                },
            )],
            origin: Seconds::from_integer(0),
        }],
    );
    handle_key(&mut app, &fake, enter);
    assert!(matches!(app.mode, Mode::EffectKeys(_)), "{:?}", app.mode);
    handle_key(&mut app, &fake, enter);
    let form = fx_state(&app)
        .unwrap()
        .form
        .as_ref()
        .expect("image matte key form");
    assert_eq!(form.kind, "image-matte key");
    let labels: Vec<&str> = form.fields.iter().map(|f| f.label).collect();
    assert_eq!(labels, vec!["time s", "path", "channel", "invert"]);
    assert_eq!(form.fields[2].previous.as_deref(), Some("alpha"));
    assert_eq!(form.fields[3].previous.as_deref(), Some("true"));

    // Tab to channel, type luma; tab to invert and toggle it with its jump key.
    let tab = KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE);
    handle_key(&mut app, &fake, tab);
    handle_key(&mut app, &fake, tab);
    for c in "luma".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    handle_key(&mut app, &fake, tab);
    handle_key(&mut app, &fake, key('i'));
    handle_key(&mut app, &fake, enter);
    assert!(matches!(app.mode, Mode::EffectKeys(_)), "{:?}", app.mode);
    let clip = clip_of(&app.project, 1);
    let Effect::ImageMatte { keys, .. } = &clip.effects[0] else {
        panic!("image matte");
    };
    assert_eq!(keys[0].channel, nle_core::timeline::ImageMatteChannel::Luma);
    assert!(!keys[0].invert);
}
