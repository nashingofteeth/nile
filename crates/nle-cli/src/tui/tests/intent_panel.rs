//! The intent-review panel: list/preview evidence, apply/undo, note/reject,
//! stale refusal, alternates and the human store transitions.

use ratatui::Terminal;
use ratatui::backend::TestBackend;

use nle_core::timeline::{Clip, Segment};
use nle_core::{
    Action, Actor, Anchor, ClipPoint, Expectation, Intent, IntentExpectation, IntentSequence,
    IntentState, IntentWork, Seconds, Target,
};
use nle_store::IntentStore;

use super::super::keys::handle_key;
use super::super::panels::intent::render_intents;
use super::super::{App, Mode};
use super::*;

fn intent_app() -> App {
    App::new(asset_project(), temp_project_path("intent-panel"))
}

fn add_intent_at(app: &App, title: &str, base_revision: u64) -> u64 {
    let store = IntentStore::at(app.project.path());
    let intent = Intent::proposed(
        "course".into(),
        "0.1".into(),
        Actor::Agent("course/0.1".into()),
        1,
        title.into(),
        base_revision,
    );
    store.create(intent).expect("intent").id
}

fn add_intent(app: &App, title: &str) -> u64 {
    add_intent_at(app, title, app.project.revision())
}

fn add_split_intent(app: &App, title: &str, at: f64) -> u64 {
    let store = IntentStore::at(app.project.path());
    let mut intent = Intent::proposed(
        "clip".into(),
        "0.1".into(),
        Actor::Agent("clip/0.1".into()),
        1,
        title.into(),
        app.project.revision(),
    );
    intent.brief = "split the opener and keep the camera check".into();
    intent.actions = vec![Action::Split { track: 0, at }];
    intent.expectations = vec![IntentExpectation {
        anchor: Anchor::Timeline {
            start: ClipPoint {
                clip: 1,
                source: Seconds::from_integer(1),
            },
            end: ClipPoint {
                clip: 1,
                source: Seconds::from_integer(2),
            },
        },
        expect: Expectation::Cam {
            asset: Some(1),
            group: None,
            tolerance_frames: 0,
        },
    }];
    store.create(intent).expect("intent").id
}

fn add_clamp_intent(app: &App, title: &str) -> u64 {
    let store = IntentStore::at(app.project.path());
    let mut intent = Intent::proposed(
        "clip".into(),
        "0.1".into(),
        Actor::Agent("clip/0.1".into()),
        1,
        title.into(),
        app.project.revision(),
    );
    intent.actions = vec![Action::Paste {
        track: 0,
        at: 0.0,
        ripple: false,
        segment: Some(Segment::Clip(Clip::new(
            0,
            1,
            Seconds::from_integer(0),
            Seconds::from_integer(99),
        ))),
    }];
    store.create(intent).expect("intent").id
}

fn add_yank_intent(app: &App, title: &str) -> u64 {
    let store = IntentStore::at(app.project.path());
    let mut intent = Intent::proposed(
        "clip".into(),
        "0.1".into(),
        Actor::Agent("clip/0.1".into()),
        1,
        title.into(),
        app.project.revision(),
    );
    intent.actions = vec![Action::Yank {
        track: 0,
        target: Target::Clip(1),
    }];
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
        app.project.revision(),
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

fn press(app: &mut App, player: &FakeMpv, code: KeyCode) {
    handle_key(app, player, KeyEvent::new(code, KeyModifiers::NONE));
}

fn type_text(app: &mut App, player: &FakeMpv, text: &str) {
    for c in text.chars() {
        press(app, player, KeyCode::Char(c));
    }
}

fn selected_id(app: &App) -> Option<u64> {
    crate::tui::intent::selected_id(app)
}

#[test]
fn the_panel_lists_a_brief_and_approves_skips_or_rejects_with_a_reason() {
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

    let text = grid(&app, 100, 20);
    assert!(text.contains("intents"), "{text}");
    assert!(text.contains("#1"), "{text}");
    assert!(text.contains("course/0.1"), "{text}");
    assert!(text.contains("Review the shoot"), "{text}");
    assert!(text.contains("approval not required"), "{text}");
    assert!(text.contains("action(s)"), "{text}");

    let player = FakeMpv::new();
    press(&mut app, &player, KeyCode::Char('a'));
    assert_eq!(store.get(first).unwrap().state, IntentState::Approved);
    assert!(
        app.message.contains(&format!("intent #{first} approved")),
        "{}",
        app.message
    );
    assert!(matches!(app.mode, Mode::Intents(_)), "the panel stays open");

    press(&mut app, &player, KeyCode::Char('j'));
    press(&mut app, &player, KeyCode::Char('s'));
    assert_eq!(store.get(second).unwrap().state, IntentState::Approved);
    assert!(store.get(second).unwrap().approval.skipped);
    assert!(app.message.contains("skipped"), "{}", app.message);

    press(&mut app, &player, KeyCode::Char('j'));
    press(&mut app, &player, KeyCode::Char('x'));
    assert!(
        matches!(&app.mode, Mode::Intents(state) if state.composer.is_some()),
        "reject opens the reason composer"
    );
    type_text(&mut app, &player, "wrong take");
    press(&mut app, &player, KeyCode::Enter);
    let rejected = store.get(third).unwrap();
    assert_eq!(rejected.state, IntentState::Rejected);
    assert_eq!(rejected.approval.reason, "wrong take");
    assert!(app.message.contains("rejected"), "{}", app.message);

    // The list refreshed, so the state labels moved with the store.
    let text = grid(&app, 100, 24);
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
    let text = grid(&app, 100, 24);
    assert!(text.contains("16:9"), "{text}");
    assert!(
        text.contains("alternate: new sequence · 1 action(s) · 0 expectation(s) · sequence step"),
        "{text}"
    );
}

#[test]
fn the_panel_renders_preview_diff_verdicts_and_bounded_refs() {
    let mut app = intent_app();
    let id = add_split_intent(&app, "Split at 1s", 1.0);
    let revision = app.project.revision();
    let depth = app.project.depth();
    cmd(&mut app, "intent");
    let text = grid(&app, 120, 34);
    assert!(text.contains(&format!("#{id}")), "{text}");
    assert!(text.contains("preview — clip/0.1"), "{text}");
    assert!(text.contains("diff seq #1:"), "{text}");
    assert!(text.contains("track 0:"), "{text}");
    assert!(text.contains("+clips"), "{text}");
    assert!(text.contains("~clips"), "{text}");
    assert!(text.contains("playhead: seq #1"), "{text}");
    assert!(text.contains("✓ pass #1 cam seq #1"), "{text}");
    assert!(text.contains("still seq #1"), "{text}");
    assert!(text.contains("sheet seq #1"), "{text}");
    assert!(text.contains("audio seq #1"), "{text}");
    assert!(text.contains("report seq #1"), "{text}");
    assert_eq!(app.project.revision(), revision, "preview is a read");
    assert_eq!(app.project.depth(), depth, "preview leaves history");
}

#[test]
fn enter_accepts_the_previewed_intent_as_one_undoable_edit() {
    let mut app = intent_app();
    let id = add_split_intent(&app, "Accept the split", 1.0);
    let before = app.project.depth();
    let before_segments = app.project.timeline.tracks[0].segments.len();
    let player = FakeMpv::new();
    cmd(&mut app, "intent");
    press(&mut app, &player, KeyCode::Enter);
    assert!(
        app.message.contains(&format!("intent #{id} applied")),
        "{}",
        app.message
    );
    assert_eq!(app.project.depth(), before + 1, "one undo entry");
    assert_eq!(
        app.project.timeline.tracks[0].segments.len(),
        before_segments + 1
    );
    assert_eq!(app.project.annotations.len(), 1, "expectation attached");
    let store = IntentStore::at(app.project.path());
    assert_eq!(store.get(id).unwrap().state, IntentState::Applied);

    // Close and undo: the single entry reverses the split and expectation.
    press(&mut app, &player, KeyCode::Char('q'));
    press(&mut app, &player, KeyCode::Char('u'));
    assert_eq!(app.project.depth(), before);
    assert_eq!(
        app.project.timeline.tracks[0].segments.len(),
        before_segments
    );
    assert!(app.project.annotations.is_empty());
}

#[test]
fn stale_preview_and_accept_refuse_naming_the_conflict() {
    let mut app = intent_app();
    let id = add_split_intent(&app, "Built on old base", 1.0);
    cmd(&mut app, "split --at 2");
    let revision = app.project.revision();
    let depth = app.project.depth();
    assert!(depth > 0);
    let player = FakeMpv::new();
    cmd(&mut app, "intent");
    let text = grid(&app, 80, 24);
    assert!(text.contains("preview refused:"), "{text}");
    assert!(text.contains("revision conflict"), "{text}");
    assert!(text.contains("built on 0"), "{text}");
    assert!(
        text.contains(&format!("project is at {revision}")),
        "{text}"
    );

    press(&mut app, &player, KeyCode::Enter);
    assert!(
        app.message.contains(&format!("intent #{id}")),
        "{}",
        app.message
    );
    assert!(app.message.contains("revision conflict"), "{}", app.message);
    assert!(app.message.contains("built on 0"), "{}", app.message);
    assert!(
        app.message.contains(&format!("project is at {revision}")),
        "{}",
        app.message
    );
    assert_eq!(app.project.revision(), revision, "refusal did not write");
    assert_eq!(app.project.depth(), depth, "refusal left undo alone");
}

#[test]
fn annotate_saves_a_review_note_and_reject_carries_the_reason() {
    let mut app = intent_app();
    let note_id = add_intent(&app, "Needs a note");
    let reject_id = add_intent(&app, "Will be rejected");
    let revision = app.project.revision();
    let store = IntentStore::at(app.project.path());
    let player = FakeMpv::new();
    cmd(&mut app, "intent");

    press(&mut app, &player, KeyCode::Char('n'));
    assert!(app.message.contains("note: type"), "{}", app.message);
    type_text(&mut app, &player, "needs a tighter cut");
    let text = grid(&app, 100, 16);
    assert!(text.contains("note> needs a tighter cut"), "{text}");
    press(&mut app, &player, KeyCode::Enter);
    let noted = store.get(note_id).unwrap();
    assert_eq!(noted.state, IntentState::Proposed);
    assert_eq!(noted.review_note, "needs a tighter cut");
    assert!(app.message.contains("note saved"), "{}", app.message);
    let text = grid(&app, 100, 20);
    assert!(text.contains("note: needs a tighter cut"), "{text}");

    press(&mut app, &player, KeyCode::Char('j'));
    assert_eq!(selected_id(&app), Some(reject_id));
    press(&mut app, &player, KeyCode::Char('x'));
    type_text(&mut app, &player, "out of focus");
    press(&mut app, &player, KeyCode::Enter);
    let rejected = store.get(reject_id).unwrap();
    assert_eq!(rejected.state, IntentState::Rejected);
    assert_eq!(rejected.approval.reason, "out of focus");
    assert_eq!(
        app.project.revision(),
        revision,
        "note/reject are store-only"
    );
}

#[test]
fn same_base_proposals_are_alternates_and_tab_cycles_them() {
    let mut app = intent_app();
    let first = add_split_intent(&app, "First take", 1.0);
    let second = add_split_intent(&app, "Second take", 2.0);
    let player = FakeMpv::new();
    cmd(&mut app, "intent");
    let text = grid(&app, 120, 30);
    assert!(
        text.contains("alternates on base r0: #2 Second take"),
        "{text}"
    );
    assert!(text.contains("~alt"), "{text}");
    assert_eq!(selected_id(&app), Some(first));

    press(&mut app, &player, KeyCode::Tab);
    assert_eq!(selected_id(&app), Some(second));
    assert!(
        app.message.contains("alternate #2 on base r0"),
        "{}",
        app.message
    );
    let text = grid(&app, 120, 30);
    assert!(
        text.contains("alternates on base r0: #1 First take"),
        "{text}"
    );
    assert!(
        text.contains("second take") || text.contains("Second take"),
        "{text}"
    );

    press(&mut app, &player, KeyCode::BackTab);
    assert_eq!(selected_id(&app), Some(first));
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
        press(&mut app, &player, KeyCode::Char('j'));
    }
    let text = grid(&app, 80, 8);
    assert!(text.contains("Intent 11"), "{text}");
    assert!(text.contains("approval not required"), "{text}");
    assert!(text.contains("action(s)"), "{text}");
}

#[test]
fn the_panel_shows_preview_clamp_warnings() {
    let mut app = intent_app();
    add_clamp_intent(&app, "Paste past media end");
    cmd(&mut app, "intent");
    let text = grid(&app, 120, 30);
    assert!(text.contains("warning:"), "{text}");
    assert!(
        text.contains("out 99") || text.contains("99"),
        "the clamp warning is visible before apply: {text}"
    );
}

#[test]
fn accept_reports_clamp_warnings() {
    let mut app = intent_app();
    let id = add_clamp_intent(&app, "Paste past media end");
    let player = FakeMpv::new();
    cmd(&mut app, "intent");
    press(&mut app, &player, KeyCode::Enter);
    assert!(
        app.message.contains(&format!("intent #{id} applied")),
        "{}",
        app.message
    );
    assert!(
        app.message.contains("out 99") || app.message.contains("99"),
        "the applied message carries the clamp repair: {}",
        app.message
    );
    let store = IntentStore::at(app.project.path());
    assert_eq!(store.get(id).unwrap().state, IntentState::Applied);
}

#[test]
fn applied_intent_reports_approval_not_required() {
    let mut app = intent_app();
    let id = add_split_intent(&app, "Accept without approval", 1.0);
    let player = FakeMpv::new();
    cmd(&mut app, "intent");
    press(&mut app, &player, KeyCode::Enter);
    let store = IntentStore::at(app.project.path());
    assert_eq!(store.get(id).unwrap().state, IntentState::Applied);

    // Reopen so the row renders from the refreshed store after direct apply.
    press(&mut app, &player, KeyCode::Char('q'));
    assert!(!matches!(app.mode, Mode::Intents(_)), "the panel closed");
    cmd(&mut app, "intent");
    let text = grid(&app, 120, 30);
    assert!(text.contains(&format!("#{id}")), "{text}");
    assert!(text.contains("approval not required"), "{text}");
    assert!(!text.contains("approved"), "{text}");
}

#[test]
fn note_composer_refuses_an_applied_intent() {
    let mut app = intent_app();
    let id = add_intent(&app, "Already accepted");
    let player = FakeMpv::new();
    cmd(&mut app, "intent");
    press(&mut app, &player, KeyCode::Enter);
    let store = IntentStore::at(app.project.path());
    assert_eq!(store.get(id).unwrap().state, IntentState::Applied);
    press(&mut app, &player, KeyCode::Char('n'));
    assert!(
        matches!(&app.mode, Mode::Intents(state) if state.composer.is_none()),
        "an applied intent cannot open a doomed note composer"
    );
    assert!(app.message.contains("applied"), "{}", app.message);
    assert!(app.message.contains("not reviewable"), "{}", app.message);
}

#[test]
fn accepting_a_register_intent_keeps_stamps_in_sync() {
    let mut app = intent_app();
    let path = app.project.path().to_path_buf();
    add_yank_intent(&app, "Yank the opener");
    let player = FakeMpv::new();
    cmd(&mut app, "intent");
    press(&mut app, &player, KeyCode::Enter);
    assert!(app.message.contains("no project change"), "{}", app.message);
    assert!(
        app.project.register().is_some(),
        "the yank wrote the register"
    );
    assert!(
        !app.external_change(),
        "accepting a register intent re-baselines the register stamp"
    );
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

#[test]
fn note_composer_still_annotates_a_rejected_intent() {
    let mut app = intent_app();
    let id = add_intent(&app, "Rejected but annotated");
    let store = IntentStore::at(app.project.path());
    let player = FakeMpv::new();
    cmd(&mut app, "intent");
    press(&mut app, &player, KeyCode::Char('x'));
    type_text(&mut app, &player, "wrong take");
    press(&mut app, &player, KeyCode::Enter);
    assert_eq!(store.get(id).unwrap().state, IntentState::Rejected);

    press(&mut app, &player, KeyCode::Char('n'));
    assert!(
        matches!(&app.mode, Mode::Intents(state) if state.composer.is_some()),
        "a rejected row can still be annotated: {}",
        app.message
    );
    type_text(&mut app, &player, "kept for the retake");
    press(&mut app, &player, KeyCode::Enter);
    let noted = store.get(id).unwrap();
    assert_eq!(noted.state, IntentState::Rejected);
    assert_eq!(noted.review_note, "kept for the retake");
    let text = grid(&app, 100, 20);
    assert!(text.contains("note: kept for the retake"), "{text}");
}
