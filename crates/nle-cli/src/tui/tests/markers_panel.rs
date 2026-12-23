//! Marker mode: the playhead-following list, composer, and its edit keys.

use super::super::keys::handle_key;
use super::super::panels::markers::render_markers;
use super::super::state::{MarkerComposer, MarkersState};
use super::super::{App, Mode};
use super::*;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

fn markers_app(playhead: f64) -> App {
    let mut app = App::new(asset_project(), temp_project_path("markers"));
    app.loaded = true;
    app.playhead = playhead;
    app
}

fn text(app: &App) -> String {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(40, 10)).unwrap();
    term.draw(|f| render_markers(f, f.area(), app)).unwrap();
    let buf = term.backend().buffer().clone();
    (0..10)
        .map(|y| {
            (0..40)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn empty_markers_panel_leaves_key_legend_to_hints_for() {
    let mut app = markers_app(0.0);
    app.mode = Mode::Markers(MarkersState {
        sel: None,
        composer: None,
    });
    let grid = text(&app);
    assert!(grid.contains("no markers on sequence #1"), "{grid}");
    assert!(
        !grid.contains("a adds one"),
        "the key legend belongs to hints_for, not the panel prose:\n{grid}"
    );
}

#[test]
fn markers_open_through_the_command_and_add_at_a_gap() {
    let fake = FakeMpv::new();
    let mut app = markers_app(4.0);
    cmd(&mut app, "markers");
    assert!(matches!(app.mode, Mode::Markers(_)), "{:?}", app.mode);

    handle_key(&mut app, &fake, key('a'));
    assert!(matches!(
        &app.mode,
        Mode::Markers(MarkersState {
            sel: None,
            composer: Some(MarkerComposer::New { at, .. })
        }) if (*at - 4.0).abs() < 1e-9
    ));
    for character in "opening shot".chars() {
        handle_key(&mut app, &fake, key(character));
    }
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );

    let marker = &app.project.annotations[0];
    assert_eq!(
        marker.kind,
        nle_core::AnnotationKind::Marker {
            text: Some("opening shot".into())
        }
    );
    assert!(
        matches!(marker.anchor, nle_core::Anchor::Sequence { .. }),
        "a point marker is sequence-level: {:?}",
        marker.anchor
    );
    assert!(app.message.contains("added"), "{}", app.message);
}

#[test]
fn e_edits_and_x_removes_the_marker_at_the_playhead() {
    let fake = FakeMpv::new();
    let mut app = markers_app(2.0);
    cmd(&mut app, "annotation add --marker first --timeline --at 2");

    cmd(&mut app, "markers");
    handle_key(&mut app, &fake, key('e'));
    assert!(matches!(
        &app.mode,
        Mode::Markers(MarkersState {
            composer: Some(MarkerComposer::Edit { .. }),
            ..
        })
    ));
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
    );
    for character in "second".chars() {
        handle_key(&mut app, &fake, key(character));
    }
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    assert_eq!(
        app.project.annotations[0].text(),
        Some("second"),
        "{:?}",
        app.project.annotations[0]
    );

    handle_key(&mut app, &fake, key('c'));
    assert_eq!(
        app.project.annotations[0].status,
        nle_core::AnnotationStatus::Resolved
    );
    handle_key(&mut app, &fake, key('x'));
    assert!(app.project.annotations.is_empty());
}

#[test]
fn marker_mode_keeps_normal_timeline_navigation() {
    let fake = FakeMpv::new();
    let mut app = markers_app(0.0);
    cmd(&mut app, "markers");
    assert!(matches!(app.mode, Mode::Markers(_)), "mode: {:?}", app.mode);
    handle_key(&mut app, &fake, key('j'));
    assert!(
        app.playhead > 0.0,
        "j must still jump to the next cut in marker mode"
    );
    assert!(matches!(app.mode, Mode::Markers(_)));
}

#[test]
fn the_composer_wraps_instead_of_truncating() {
    let mut app = markers_app(1.0);
    app.mode = Mode::Markers(MarkersState {
        sel: None,
        composer: Some(MarkerComposer::New {
            at: 1.0,
            text: "one two three four five six seven".into(),
        }),
    });
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(30, 8)).unwrap();
    term.draw(|f| render_markers(f, f.area(), &app)).unwrap();
    let buf = term.backend().buffer().clone();
    let rendered: String = (0..8)
        .map(|y| {
            (0..30)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        rendered.contains("seven"),
        "a long title wraps, not truncates:\n{rendered}"
    );
    assert!(text(&app).contains("paused"), "{rendered}");
}

#[test]
fn the_panel_lists_markers_in_timeline_order() {
    let mut app = markers_app(0.0);
    cmd(&mut app, "annotation add --marker late --timeline --at 5");
    cmd(&mut app, "annotation add --marker early --timeline --at 1");
    cmd(&mut app, "markers");
    let rendered = text(&app);
    let early = rendered.find("early").expect("early marker");
    let late = rendered.find("late").expect("late marker");
    assert!(early < late, "{rendered}");
}

#[test]
fn m_opens_and_closes_marker_mode_without_quitting() {
    let fake = FakeMpv::new();
    let mut app = markers_app(0.0);
    handle_key(&mut app, &fake, key('m'));
    assert!(matches!(app.mode, Mode::Markers(_)), "{:?}", app.mode);
    handle_key(&mut app, &fake, key('m'));
    assert!(matches!(app.mode, Mode::Normal));
    assert!(!app.quit, "closing marker mode must not quit nile");

    handle_key(&mut app, &fake, key('m'));
    handle_key(&mut app, &fake, key('q'));
    assert!(matches!(app.mode, Mode::Normal));
    assert!(!app.quit);

    handle_key(&mut app, &fake, key('m'));
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
    );
    assert!(matches!(app.mode, Mode::Normal));
    assert!(!app.quit);
}

#[test]
fn intercepted_marker_key_cancels_a_pending_sequence() {
    let fake = FakeMpv::new();
    let mut app = markers_app(0.0);
    cmd(&mut app, "markers");
    handle_key(&mut app, &fake, key('d'));
    assert_eq!(app.pending, Pending::D);
    handle_key(&mut app, &fake, key('c'));
    assert_eq!(
        app.pending,
        Pending::None,
        "the marker resolve key cancels the pending d sequence"
    );
    assert!(matches!(app.mode, Mode::Markers(_)));
}

#[test]
fn arrows_select_a_marker_and_enter_jumps_to_it() {
    let fake = FakeMpv::new();
    let mut app = markers_app(0.0);
    cmd(&mut app, "annotation add --marker first --timeline --at 1");
    cmd(&mut app, "annotation add --marker second --timeline --at 5");
    cmd(&mut app, "markers");

    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Down, KeyModifiers::NONE),
    );
    assert_eq!(
        app.playhead, 0.0,
        "selection does not move the playhead yet"
    );
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    assert!((app.playhead - 1.0).abs() < 1e-9, "{}", app.playhead);

    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Down, KeyModifiers::NONE),
    );
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    assert!((app.playhead - 5.0).abs() < 1e-9, "{}", app.playhead);
}

#[test]
fn marker_panel_and_next_see_the_shifted_time_after_a_ripple_trim() {
    let mut app = markers_app(0.0);
    cmd(
        &mut app,
        "annotation add --marker shifted --timeline --at 2",
    );
    cmd(&mut app, "trim-in --at 1 --ripple");
    // asset_project clip #1 is [0,3); trimming its head to 1 moves t=2 to 1.
    assert_eq!(
        app.project
            .annotation_span(&app.project.annotations[0])
            .map(|(start, _)| start),
        Some(nle_core::Seconds::from_integer(1)),
        "the sequence marker followed the removed head"
    );
    cmd(&mut app, "markers");
    let rendered = text(&app);
    assert!(rendered.contains("shifted"), "{rendered}");
    assert!(rendered.contains("0:01"), "{rendered}");
    let notice = cmd(&mut app, "marker next");
    assert!(notice.contains("marker →"), "{notice}");
}
