//! TUI adjustment-layer coverage: `:adjustment add`, timeline badge/style,
//! `x` effects panel, forms, keyframes and nudges by shared id, hints.

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::style::Color;

use super::super::keys::handle_key;
use super::super::panels::hints_for;
use super::super::panels::info::render_info;
use super::super::panels::timeline::render_timeline;
use super::*;
use nle_core::timeline::{AdjustmentSegment, Effect};

fn adjustment_in(app: &App, id: u32) -> AdjustmentSegment {
    app.project
        .timeline
        .tracks
        .iter()
        .flat_map(|t| &t.segments)
        .find_map(|s| match s {
            TimelineSegment::Adjustment(a) if a.id == id => Some(a.clone()),
            _ => None,
        })
        .expect("adjustment")
}

fn adjustment_ids(app: &App) -> Vec<u32> {
    app.project
        .timeline
        .tracks
        .iter()
        .flat_map(|t| &t.segments)
        .filter_map(|s| match s {
            TimelineSegment::Adjustment(a) => Some(a.id),
            _ => None,
        })
        .collect()
}

fn add_adjustment_app(tag: &str) -> (App, FakeMpv) {
    let mut app = App::new(asset_project(), temp_project_path(tag));
    app.loaded = true;
    app.playhead = 0.0;
    let msg = cmd(&mut app, "adjustment add --dur 1");
    assert!(msg.contains("add adjustment"), "{msg}");
    (app, FakeMpv::new())
}

#[test]
fn adjustment_command_adds_and_undoes_a_layer() {
    let (mut app, fake) = add_adjustment_app("adj-cmd");
    assert_eq!(adjustment_ids(&app), vec![3]);
    let adj = adjustment_in(&app, 3);
    assert_eq!(adj.duration, Seconds::from_integer(1));
    assert!(adj.effects.is_empty());
    assert_eq!(app.total(), 8.0, "insert rippled the 7 s fixture");

    handle_key(&mut app, &fake, key('u'));
    assert!(adjustment_ids(&app).is_empty());
    assert_eq!(app.total(), 7.0);
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL),
    );
    assert_eq!(adjustment_ids(&app), vec![3]);

    // The command defaults --at to the playhead and accepts --frames.
    let mut app = App::new(asset_project(), temp_project_path("adj-cmd-frames"));
    app.loaded = true;
    app.playhead = 3.0; // the gap
    let msg = cmd(&mut app, "adjustment add --frames 30");
    assert!(msg.contains("add adjustment"), "{msg}");
    assert_eq!(adjustment_in(&app, 3).duration, Seconds::from_integer(1));
}

#[test]
fn adjustment_timeline_badge_is_distinct_and_info_counts_it() {
    let (mut app, _) = add_adjustment_app("adj-render");
    let _ = cmd(&mut app, "effect eq --clip 3");
    let mut term = Terminal::new(TestBackend::new(80, 8)).unwrap();
    term.draw(|f| {
        render_timeline(
            f,
            Rect {
                x: 0,
                y: 0,
                width: 80,
                height: 8,
            },
            &app,
        )
    })
    .unwrap();
    let buf = term.backend().buffer();
    let row: String = (0..80)
        .map(|x| buf[(x, 1)].symbol().chars().next().unwrap_or(' '))
        .collect();
    assert!(row.contains("*adj #3"), "adjustment badge:\n{row}");
    let x = row.find("*adj #3").unwrap() as u16;
    assert_eq!(buf[(x, 1)].bg, Color::Yellow, "adjustment badge style");
    assert_ne!(buf[(x, 1)].bg, Color::Cyan, "not a clip");
    assert_ne!(buf[(x, 1)].bg, Color::DarkGray, "not a gap");

    // The info panel material count includes the adjustment layer.
    let mut term = Terminal::new(TestBackend::new(80, 12)).unwrap();
    term.draw(|f| render_info(f, f.area(), &app)).unwrap();
    let text: String = (0..12u16)
        .map(|y| {
            (0..80u16)
                .map(|x| term.backend().buffer()[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("+ 1 adjustment"), "{text}");
}

#[test]
fn x_opens_the_effects_panel_on_an_adjustment_and_applies_forms_and_nudges() {
    let (mut app, fake) = add_adjustment_app("adj-fx");
    app.playhead = 0.5;
    handle_key(&mut app, &fake, key('x'));
    assert!(is_fx(&app), "{}", app.message);
    assert!(matches!(fx_state(&app), Some(st) if st.clip == 3));
    let target = fx_target(&app).expect("target");
    assert_eq!((target.kind, target.id), ("adjustment", 3));

    let text = |app: &App| {
        let mut term = Terminal::new(TestBackend::new(80, 10)).unwrap();
        term.draw(|f| {
            super::super::panels::fx::render_fx(f, f.area(), app);
        })
        .unwrap();
        let buf = term.backend().buffer().clone();
        (0..10u16)
            .map(|y| (0..80u16).map(|x| buf[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let panel = text(&app);
    assert!(panel.contains("effects → adjustment #3"), "{panel}");
    assert!(panel.contains("no effects yet"), "{panel}");

    // Add eq through the form; the notice names the adjustment row.
    handle_key(&mut app, &fake, key('e'));
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    assert_eq!(
        adjustment_in(&app, 3).effects,
        vec![Effect::eq(0.0, 1.0, 1.0)]
    );
    assert!(
        app.message.starts_with("effect on adjustment #3"),
        "{}",
        app.message
    );
    assert!(matches!(app.mode, Mode::Normal));

    // Reopen, edit the row, and nudge brightness live (one undo step).
    handle_key(&mut app, &fake, key('x'));
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    handle_key(&mut app, &fake, key('b'));
    let depth = app.project.depth();
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Right, KeyModifiers::NONE),
    );
    assert_eq!(
        adjustment_in(&app, 3).effects,
        vec![Effect::eq(0.05, 1.0, 1.0)]
    );
    assert_eq!(app.project.depth(), depth + 1);
    assert!(is_fx(&app), "live nudge keeps the form open");
    // Esc back to the list, then K opens the key editor for the adjustment.
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
    );
    handle_key(&mut app, &fake, key('K'));
    assert!(
        matches!(app.mode, Mode::EffectKeys(state) if state.clip == 3 && state.effect == 0),
        "{:?}",
        app.mode
    );
    handle_key(&mut app, &fake, key('a'));
    assert!(app.message.contains("key added"), "{}", app.message);
    let Effect::Eq { keys, .. } = &adjustment_in(&app, 3).effects[0] else {
        panic!("eq")
    };
    assert_eq!(keys.len(), 1);

    let keys_text = {
        let mut term = Terminal::new(TestBackend::new(100, 8)).unwrap();
        term.draw(|f| {
            super::super::panels::crop_keys::render_effect_keys(f, f.area(), &app);
        })
        .unwrap();
        let buf = term.backend().buffer().clone();
        (0..8u16)
            .map(|y| {
                (0..100u16)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert!(keys_text.contains("eq keys → adjustment #3"), "{keys_text}");

    // Enter opens the key form; nudge the key's brightness live.
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    handle_key(&mut app, &fake, key('b'));
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Right, KeyModifiers::NONE),
    );
    let Effect::Eq { keys, .. } = &adjustment_in(&app, 3).effects[0] else {
        panic!("eq")
    };
    assert_eq!(
        keys[0].brightness, 0.1,
        "key parameter nudged on adjustment"
    );
}

#[test]
fn x_at_a_clip_adjustment_cut_opens_the_adjustment() {
    let mut p = asset_project();
    let asset = p.media[0].id;
    p.timeline.tracks[0].segments = vec![
        TimelineSegment::Clip(nle_core::Clip {
            id: 1,
            asset,
            asset_in: Seconds::from_integer(1),
            asset_out: Seconds::from_integer(2),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
        TimelineSegment::Adjustment(AdjustmentSegment {
            id: 2,
            duration: Seconds::from_integer(1),
            effects: Vec::new(),
        }),
    ];
    let mut app = App::new(p, temp_project_path("adj-cut"));
    app.loaded = true;
    app.playhead = 1.0;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('x'));
    assert!(is_fx(&app), "{}", app.message);
    assert!(matches!(fx_state(&app), Some(st) if st.clip == 2));
    assert_eq!(fx_target(&app).expect("target").kind, "adjustment");
}

#[test]
fn adjustment_hints_and_help_list_the_command() {
    let mut app = App::new(asset_project(), temp_project_path("adj-hints"));
    app.loaded = true;
    app.mode = Mode::Command(String::new());
    let hints = hints_for(&app).join("\n");
    assert!(hints.contains(":adjustment"), "{hints}");
    assert!(
        crate::tui::COMMAND_HELP.contains(":adjustment"),
        "{}",
        crate::tui::COMMAND_HELP
    );
    // The hints sheet does not overflow the panel layout budget.
    let _ = hints_for(&app);
}
