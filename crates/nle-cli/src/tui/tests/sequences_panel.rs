//! The sequence switcher: snapshot rows/details, selection, switching and
//! the command-line prefill keys.

use nle_core::edit::History;
use nle_core::{ExportPreset, Fit, VideoSettings};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

use super::super::keys::handle_key;
use super::super::panels::render;
use super::super::panels::sequences::render_sequences;
use super::super::sequences::{open_sequences, set_sel};
use super::*;
use crate::session::Session;

/// A root sequence plus a derived one: two ids, distinct names, an origin
/// marker, a non-stretch fit and a sound-source marker in one fixture.
fn sequences_app() -> App {
    let mut p = asset_project();
    p.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    p.sequence_mut(1).expect("root").manual_edits = 2;
    let id = p
        .derive_sequence_with_fit(
            1,
            "Vertical",
            Some(Seconds::new(30, 1)),
            Some(VideoSettings {
                width: 1080,
                height: 1920,
            }),
            Some(ExportPreset::Preview),
            Some(Fit::Contain),
        )
        .expect("derived sequence");
    assert_eq!(id, 2, "the fixture must distinguish id from index");
    let derived = p.sequence_mut(2).expect("derived");
    derived.audio_source = nle_core::AudioSource::Tracks;
    derived.playhead = Seconds::from_integer(1);
    let mut app = App::new(p, temp_project_path("sequences-panel"));
    app.loaded = true;
    app
}

fn grid(app: &App, width: u16, height: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
    term.draw(|f| render_sequences(f, f.area(), app)).unwrap();
    let buf = term.backend().buffer();
    (0..height)
        .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

fn stored_sel(app: &App) -> usize {
    match &app.mode {
        Mode::Sequences(state) => state.sel,
        other => panic!("not in the sequence switcher: {other:?}"),
    }
}

/// Type a whole `:cmd` through the real key path, ending with Enter.
fn type_command(app: &mut App, player: &FakeMpv, line: &str) {
    handle_key(app, player, key(':'));
    for c in line.chars() {
        handle_key(app, player, key(c));
    }
    handle_key(
        app,
        player,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
}

#[test]
fn the_panel_lists_rows_names_markers_and_the_selected_details() {
    let mut app = sequences_app();
    open_sequences(&mut app);
    assert_eq!(app.message, "sequences: 2");

    let text = grid(&app, 100, 10);
    assert!(text.contains("sequences"), "{text}");
    assert!(
        text.contains("*#1 Sequence 1 · balanced · 2 manual edit(s)"),
        "{text}"
    );
    assert!(
        text.contains("#2 Vertical · preview · from #1 · fit contain · sound tracks"),
        "{text}"
    );
    // The active row's details (selection starts there).
    for detail in [
        "root",
        "30/1 fps",
        "320×240",
        "audio mix",
        "2 clip(s)",
        "playhead",
    ] {
        assert!(text.contains(detail), "missing {detail:?}:\n{text}");
    }

    set_sel(&mut app, 1);
    let derived = grid(&app, 100, 10);
    assert!(derived.contains("derived from #1"), "{derived}");
    assert!(derived.contains("1080×1920"), "{derived}");
    assert!(derived.contains("audio tracks"), "{derived}");
}

#[test]
fn jk_and_the_ends_keys_move_the_selection() {
    let mut app = sequences_app();
    open_sequences(&mut app);
    let player = FakeMpv::new();

    handle_key(&mut app, &player, key('j'));
    assert_eq!(stored_sel(&app), 1);
    handle_key(&mut app, &player, key('j'));
    assert_eq!(stored_sel(&app), 1, "the cursor clamps at the last row");
    handle_key(&mut app, &player, key('k'));
    assert_eq!(stored_sel(&app), 0);
    handle_key(&mut app, &player, key('G'));
    assert_eq!(stored_sel(&app), 1);
    handle_key(&mut app, &player, key('g'));
    assert_eq!(stored_sel(&app), 0);
    handle_key(&mut app, &player, key('g'));
    assert_eq!(stored_sel(&app), 0, "`gg` lands where a single `g` does");
}

#[test]
fn enter_switches_to_the_selected_sequence_and_closes() {
    let mut app = sequences_app();
    open_sequences(&mut app);
    let player = FakeMpv::new();

    handle_key(&mut app, &player, key('j'));
    handle_key(&mut app, &player, key('G'));
    handle_key(
        &mut app,
        &player,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    assert_eq!(app.project.active_id(), 2);
    assert_eq!(app.playhead, 1.0, "the target's stored playhead wins");
    assert!(matches!(app.mode, Mode::Normal));
    assert!(app.message.contains("sequence #2"), "{}", app.message);
}

#[test]
fn entering_on_the_active_row_just_closes() {
    let mut app = sequences_app();
    open_sequences(&mut app);
    let player = FakeMpv::new();

    handle_key(
        &mut app,
        &player,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    assert_eq!(app.project.active_id(), 1);
    assert!(matches!(app.mode, Mode::Normal));
    assert_eq!(app.message, "timeline");
}

#[test]
fn q_closes_and_the_status_row_says_sequences() {
    let mut app = sequences_app();
    open_sequences(&mut app);
    assert!(
        status_row(&app).contains("SEQUENCES"),
        "{}",
        status_row(&app)
    );

    let player = FakeMpv::new();
    handle_key(&mut app, &player, key('q'));
    assert!(matches!(app.mode, Mode::Normal));
    assert_eq!(app.message, "timeline");
}

#[test]
fn add_derive_and_regenerate_prefill_the_selected_id() {
    let mut app = sequences_app();
    open_sequences(&mut app);
    let player = FakeMpv::new();

    handle_key(&mut app, &player, key('j'));
    assert_eq!(stored_sel(&app), 1);

    handle_key(&mut app, &player, key('a'));
    assert!(
        matches!(&app.mode, Mode::Command(line) if line == "sequence add "),
        "{:?}",
        app.mode
    );
    assert!(app.message.contains("complete"), "{}", app.message);

    open_sequences(&mut app);
    set_sel(&mut app, 1);
    handle_key(&mut app, &player, key('D'));
    assert!(
        matches!(&app.mode, Mode::Command(line) if line == "sequence derive --from 2 --name "),
        "{:?}",
        app.mode
    );

    open_sequences(&mut app);
    set_sel(&mut app, 1);
    handle_key(&mut app, &player, key('R'));
    assert!(
        matches!(&app.mode, Mode::Command(line) if line == "sequence regenerate 2"),
        "{:?}",
        app.mode
    );
}

#[test]
fn r_rereads_the_list_and_clamps_the_cursor() {
    let mut app = sequences_app();
    open_sequences(&mut app);
    set_sel(&mut app, 1);
    assert_eq!(stored_sel(&app), 1);

    // The sequence list shrank under the snapshot.
    app.project = Session::from_history(
        asset_project(),
        History::default(),
        temp_project_path("sequences-shrunk"),
    );
    let player = FakeMpv::new();
    handle_key(&mut app, &player, key('r'));

    let Mode::Sequences(state) = &app.mode else {
        panic!("the panel stays open");
    };
    assert_eq!(state.rows.len(), 1);
    assert_eq!(state.sel, 0, "the stored cursor shrank with the list");
    assert_eq!(app.message, "sequences reloaded");
}

#[test]
fn a_long_list_scrolls_the_selected_row_into_view() {
    let mut p = asset_project();
    for i in 0..10 {
        p.add_sequence(format!("Take {i}"), None, None)
            .expect("sequence");
    }
    let mut app = App::new(p, temp_project_path("sequences-scroll"));
    open_sequences(&mut app);
    set_sel(&mut app, usize::MAX);

    let text = grid(&app, 80, 6);
    assert!(text.contains("Take 9"), "{text}");
}

#[test]
fn seq_opens_the_panel_and_sequence_ls_still_prints() {
    let mut app = sequences_app();

    let notice = cmd(&mut app, "seq");
    assert!(matches!(app.mode, Mode::Sequences(_)), "{notice}");
    assert_eq!(notice, "sequences: 2");

    let player = FakeMpv::new();
    handle_key(&mut app, &player, key('q'));
    let listed = cmd(&mut app, "sequence ls");
    assert!(matches!(app.mode, Mode::Normal));
    assert!(listed.contains("2 sequence(s)"), "{listed}");
    assert!(
        listed.contains("#1 Sequence 1 · balanced · 2 manual edit(s)"),
        "{listed}"
    );
    assert!(
        listed.contains("#2 Vertical · preview · from #1 · fit contain · sound tracks"),
        "{listed}"
    );
}

// The `:cmd` line keeps the panel after Enter. Driving the real `handle_key`
// path covers the `Mode::Sequences` arm in `command_key`'s guard, not just
// the dispatcher `run_command` bypasses.
#[test]
fn typed_bare_seq_and_sequence_keep_the_panel_and_its_notice() {
    let mut app = sequences_app();
    let player = FakeMpv::new();

    type_command(&mut app, &player, "seq");
    assert!(
        matches!(app.mode, Mode::Sequences(_)),
        "seq left {:?}",
        app.mode
    );
    assert_eq!(app.message, "sequences: 2");

    handle_key(&mut app, &player, key('q'));
    type_command(&mut app, &player, "sequence");
    assert!(
        matches!(app.mode, Mode::Sequences(_)),
        "bare sequence left {:?}",
        app.mode
    );
    assert_eq!(app.message, "sequences: 2");
}

// The direct render tests bypass `panels::render`, so this proves the info
// area dispatch, status tag and hints all come together in the real frame.
#[test]
fn the_full_frame_routes_the_sequences_panel_and_hints() {
    let mut app = sequences_app();
    open_sequences(&mut app);
    let mut term = Terminal::new(TestBackend::new(100, 24)).unwrap();
    term.draw(|f| render(f, &app)).unwrap();
    let buf = term.backend().buffer();
    let text = (0..24)
        .map(|y| (0..100).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains(" sequences "), "{text}");
    assert!(text.contains("SEQUENCES"), "{text}");
    assert!(text.contains("R regenerate"), "{text}");
    assert!(text.contains("enter switch"), "{text}");
}

// A valid project always has a sequence, but the snapshot is a value: guard
// the empty list a future source (a filtered view?) could hand the panel.
#[test]
fn an_empty_snapshot_shows_the_empty_state() {
    let mut app = App::new(asset_project(), temp_project_path("sequences-empty"));
    app.mode = Mode::Sequences(SequencesState {
        rows: Vec::new(),
        sel: 0,
    });
    let text = grid(&app, 80, 6);
    assert!(text.contains("no sequences — :sequence add NAME"), "{text}");
}
