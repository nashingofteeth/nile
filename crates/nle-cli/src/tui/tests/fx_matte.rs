//! Matte effect form: fields, defaults, staged nudge and apply.

use super::super::keys::handle_key;
use super::*;
use nle_core::timeline::Effect;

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
