//! The intent-review panel: list/brief rendering and the human
//! approve/skip/reject keys writing only the store.

use ratatui::Terminal;
use ratatui::backend::TestBackend;

use nle_core::{Action, Actor, Intent, IntentSequence, IntentState, IntentStore, IntentWork};

use super::super::keys::handle_key;
use super::super::panels::intent::render_intents;
use super::super::{App, Mode};
use super::*;

fn intent_app() -> App {
    App::new(asset_project(), temp_project_path("intent-panel"))
}

fn add_intent(app: &App, title: &str) -> u64 {
    let store = IntentStore::at(app.project.path());
    let intent = Intent::proposed(
        "course".into(),
        "0.1".into(),
        Actor::Agent("course/0.1".into()),
        1,
        title.into(),
        7,
    );
    store.create(intent).expect("intent").id
}

fn add_alternate_intent(app: &App, title: &str) -> u64 {
    let store = IntentStore::at(app.project.path());
    let mut intent = Intent::proposed(
        "clip".into(),
        "0.1".into(),
        Actor::Agent("clip/0.1".into()),
        1,
        title.into(),
        7,
    );
    intent.brief = "9:16 primary; 16:9 alternate.".into();
    intent.alternate = Some(IntentWork {
        sequence_plan: Some(IntentSequence::Create {
            name: "Alternate".into(),
            fps: None,
            video: None,
            canvas: None,
            fit: None,
            preset: None,
            audio_source: None,
        }),
        sequence: 0,
        actions: vec![Action::Undo],
        expectations: Vec::new(),
        scope: Default::default(),
        payload: serde_json::json!({"aspect": "16x9"}),
    });
    store.create(intent).expect("intent").id
}

fn grid(app: &App, width: u16, height: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
    term.draw(|f| render_intents(f, f.area(), app)).unwrap();
    let buf = term.backend().buffer();
    (0..height)
        .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_panel_lists_a_brief_and_approves_skips_or_rejects() {
    let mut app = intent_app();
    let first = add_intent(&app, "Review the shoot");
    let second = add_intent(&app, "Pick the opener");
    let third = add_intent(&app, "Cut the ending");
    let store = IntentStore::at(app.project.path());
    let revision = app.project.revision();
    let depth = app.project.depth();
    let playhead = app.project.playhead;

    let notice = cmd(&mut app, "intent");
    assert!(matches!(app.mode, Mode::Intents(_)), "{notice}");
    assert_eq!(notice, "intents: 3");

    let text = grid(&app, 100, 10);
    assert!(text.contains("intents"), "{text}");
    assert!(text.contains("#1"), "{text}");
    assert!(text.contains("course/0.1"), "{text}");
    assert!(text.contains("Review the shoot"), "{text}");
    assert!(text.contains("approval not required"), "{text}");
    assert!(text.contains("action(s)"), "{text}");

    let player = FakeMpv::new();
    let press = |app: &mut App, c| {
        handle_key(
            app,
            &player,
            KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE),
        )
    };

    press(&mut app, 'a');
    assert_eq!(store.get(first).unwrap().state, IntentState::Approved);
    assert!(
        app.message.contains(&format!("intent #{first} approved")),
        "{}",
        app.message
    );
    assert!(matches!(app.mode, Mode::Intents(_)), "the panel stays open");

    press(&mut app, 'j');
    press(&mut app, 's');
    assert_eq!(store.get(second).unwrap().state, IntentState::Approved);
    assert!(store.get(second).unwrap().approval.skipped);
    assert!(app.message.contains("skipped"), "{}", app.message);

    press(&mut app, 'j');
    press(&mut app, 'x');
    assert_eq!(store.get(third).unwrap().state, IntentState::Rejected);
    assert!(app.message.contains("rejected"), "{}", app.message);

    // The list refreshed, so the state labels moved with the store.
    let text = grid(&app, 100, 10);
    assert!(text.contains("approved"), "{text}");
    assert!(text.contains("rejected"), "{text}");
    assert_eq!(
        app.project.revision(),
        revision,
        "review leaves the project revision"
    );
    assert_eq!(app.project.depth(), depth, "review leaves undo history");
    assert_eq!(app.project.playhead, playhead, "review leaves the playhead");
}

#[test]
fn the_panel_shows_the_alternate_work() {
    let mut app = intent_app();
    add_alternate_intent(&app, "Dual aspect");
    cmd(&mut app, "intent");
    let text = grid(&app, 100, 12);
    assert!(text.contains("16:9"), "{text}");
    assert!(
        text.contains("alternate: new sequence · 1 action(s) · 0 expectation(s) · sequence step"),
        "{text}"
    );
}

#[test]
fn the_selected_rows_details_stay_visible_in_a_long_list() {
    let mut app = intent_app();
    for i in 0..12 {
        add_intent(&app, &format!("Intent {i}"));
    }
    cmd(&mut app, "intent");
    let player = FakeMpv::new();
    for _ in 0..11 {
        handle_key(
            &mut app,
            &player,
            KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE),
        );
    }
    let text = grid(&app, 80, 8);
    assert!(text.contains("Intent 11"), "{text}");
    assert!(text.contains("approval not required"), "{text}");
    assert!(text.contains("action(s)"), "{text}");
}
