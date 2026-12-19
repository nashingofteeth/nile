//! Colour-control eq form fields and jump keys.

use super::super::keys::handle_key;
use super::*;
use nle_core::timeline::Effect;

#[test]
fn effects_panel_eq_form_exposes_and_edits_colour_controls() {
    let fake = FakeMpv::new();
    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    let mut app = App::new(asset_project(), temp_project_path("fx-eq-colour"));
    app.loaded = true;
    app.playhead = 1.0;
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, key('e'));
    {
        let form = fx_state(&app).unwrap().form.as_ref().expect("eq form");
        assert_eq!(form.kind, "eq");
        let fields: Vec<(&str, Option<&str>, Option<char>)> = form
            .fields
            .iter()
            .map(|f| (f.label, f.previous.as_deref(), f.key))
            .collect();
        assert_eq!(
            fields,
            vec![
                ("brightness", Some("0"), Some('b')),
                ("contrast", Some("1"), Some('c')),
                ("saturation", Some("1"), Some('s')),
                ("temperature K", Some("6500"), Some('k')),
                ("tint", Some("0"), Some('i')),
                ("highlights", Some("0"), Some('h')),
                ("shadows", Some("0"), Some('d')),
            ]
        );
        let hints = super::super::panels::hints_for(&app);
        let text = hints.join("\n");
        assert!(text.contains("temperature 6500 K"), "{text}");
        assert!(text.contains("tint 0"), "{text}");
        assert!(text.contains("highlights 0"), "{text}");
        assert!(text.contains("shadows 0"), "{text}");
    }
    for (jump, value) in [('k', "4000"), ('i', "0.25"), ('h', "-0.3"), ('d', "0.4")] {
        handle_key(&mut app, &fake, key(jump));
        for c in value.chars() {
            handle_key(&mut app, &fake, key(c));
        }
    }
    handle_key(&mut app, &fake, enter);
    assert!(matches!(app.mode, Mode::Normal));
    assert_eq!(
        clip_of(&app.project, 1).effects.last(),
        Some(&Effect::Eq {
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            temperature: 4000.0,
            tint: 0.25,
            highlights: -0.3,
            shadows: 0.4,
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        })
    );
}
