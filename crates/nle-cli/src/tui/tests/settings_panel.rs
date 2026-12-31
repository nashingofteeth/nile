//! The settings panel: `S` toggle, cycling editable fields, fade prefill and
//! the read-only summary.

use nle_core::{AudioSource, ExportPreset, Fit, VideoSettings};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

use super::super::keys::handle_key;
use super::super::panels::settings::render_settings;
use super::super::panels::{hints_for, render};
use super::super::settings::SETTING_FIELDS;
use super::*;

fn grid(app: &App, width: u16, height: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
    term.draw(|f| render_settings(f, f.area(), app)).unwrap();
    let buf = term.backend().buffer();
    (0..height)
        .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

fn enter() -> KeyEvent {
    KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)
}

fn open() -> (App, FakeMpv) {
    let mut project = asset_project();
    project.video = Some(VideoSettings {
        width: 640,
        height: 360,
    });
    let mut app = App::new(project, temp_project_path("settings"));
    app.loaded = true;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('S'));
    (app, fake)
}

#[test]
fn s_opens_the_settings_panel_with_the_active_sequence_summary() {
    let (mut app, fake) = open();
    assert!(matches!(app.mode, Mode::Settings(SettingsState { sel: 0 })));
    let text = grid(&app, 80, 16);
    for want in [
        "settings — sequence #1 Sequence 1",
        "fit",
        "stretch",
        "preset",
        "balanced",
        "30/1 fps",
        "640×360",
        "1 sequence(s) · 1 asset(s)",
    ] {
        assert!(text.contains(want), "missing {want:?}:\n{text}");
    }
    assert!(
        status_row(&app).contains("SETTINGS"),
        "{}",
        status_row(&app)
    );
    let hints = hints_for(&app).join(" ");
    assert!(hints.contains("S/q close"), "{hints}");

    handle_key(&mut app, &fake, key('S'));
    assert!(matches!(app.mode, Mode::Normal));
    assert_eq!(app.message, "timeline");
}

#[test]
fn enter_and_space_cycle_fit_preset_sound_and_normalize() {
    let (mut app, fake) = open();

    handle_key(&mut app, &fake, enter());
    assert_eq!(app.project.fit, Fit::Contain);
    handle_key(&mut app, &fake, key(' '));
    assert_eq!(app.project.fit, Fit::Cover);
    handle_key(&mut app, &fake, enter());
    assert_eq!(app.project.fit, Fit::Stretch);

    handle_key(&mut app, &fake, key('j'));
    handle_key(&mut app, &fake, enter());
    assert_eq!(app.project.export_preset, ExportPreset::Max);

    handle_key(&mut app, &fake, key('j'));
    handle_key(&mut app, &fake, enter());
    assert_eq!(app.project.audio_source, AudioSource::Tracks);

    handle_key(&mut app, &fake, key('j'));
    app.project.save_pairs = 0;
    handle_key(&mut app, &fake, enter());
    assert!(app.project.audio.normalize, "normalize toggled on");
    assert_eq!(
        app.project.save_pairs, 1,
        "normalize saves the project/history pair once"
    );

    // The audio write is undoable; close first so `u` is the normal key.
    handle_key(&mut app, &fake, key('S'));
    handle_key(&mut app, &fake, key('u'));
    assert!(!app.project.audio.normalize, "undo removes the normalize");
}

#[test]
fn fade_fields_prefill_and_read_only_fields_explain() {
    let (mut app, fake) = open();
    for _ in 0..4 {
        handle_key(&mut app, &fake, key('j'));
    }
    assert_eq!(SETTING_FIELDS[4].label(), "fade in");
    handle_key(&mut app, &fake, enter());
    assert!(
        matches!(&app.mode, Mode::Command(line) if line == "sequence audio --fade-in "),
        "{:?}",
        app.mode
    );
    assert!(app.message.contains("fade in"), "{}", app.message);

    let (mut app, fake) = open();
    for _ in 0..6 {
        handle_key(&mut app, &fake, key('j'));
    }
    handle_key(&mut app, &fake, enter());
    assert!(matches!(app.mode, Mode::Settings(_)));
    assert!(app.message.contains("read-only"), "{}", app.message);

    let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
    term.draw(|f| render(f, &app)).unwrap();
    let text: String = term
        .backend()
        .buffer()
        .content
        .chunks(80)
        .map(|row| row.iter().map(|c| c.symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains(" settings "), "{text}");
    assert!(text.contains("SETTINGS"), "{text}");
}

#[test]
fn g_and_escape_navigate_and_close() {
    let (mut app, fake) = open();
    handle_key(&mut app, &fake, key('G'));
    let Mode::Settings(state) = app.mode else {
        panic!("still settings");
    };
    assert_eq!(state.sel, SETTING_FIELDS.len() - 1);
    handle_key(&mut app, &fake, key('g'));
    let Mode::Settings(state) = app.mode else {
        panic!("still settings");
    };
    assert_eq!(state.sel, 0);
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
    );
    assert!(matches!(app.mode, Mode::Normal));
}
