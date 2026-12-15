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
        query: None,
        goto: None,
    });
    let text = grid(&app, 80, 6);
    assert!(text.contains("no sequences — :sequence add NAME"), "{text}");
}

#[test]
fn rows_sort_by_name_case_insensitively_and_sequence_ls_agrees() {
    let mut p = asset_project();
    let zeta = p.add_sequence("zeta", None, None).unwrap();
    let alpha = p.add_sequence("Alpha", None, None).unwrap();
    let beta = p.add_sequence("beta", None, None).unwrap();
    let mut app = App::new(p, temp_project_path("sequences-sort"));

    let listed = cmd(&mut app, "sequence ls");
    let pos = |name: &str| {
        listed
            .find(name)
            .unwrap_or_else(|| panic!("{name}: {listed}"))
    };
    assert!(
        pos("Alpha") < pos("beta")
            && pos("beta") < pos("Sequence 1")
            && pos("Sequence 1") < pos("zeta"),
        "sequence ls sorts by name:\n{listed}"
    );

    open_sequences(&mut app);
    let Mode::Sequences(state) = &app.mode else {
        panic!("panel open");
    };
    let ids: Vec<u32> = state.rows.iter().map(|row| row.id).collect();
    assert_eq!(ids, vec![alpha, beta, 1, zeta]);
}

#[test]
fn slash_filters_the_panel_and_enter_switches_the_match() {
    let mut app = sequences_app();
    open_sequences(&mut app);
    let player = FakeMpv::new();

    handle_key(&mut app, &player, key('/'));
    for c in "ver".chars() {
        handle_key(&mut app, &player, key(c));
    }
    let text = grid(&app, 100, 10);
    assert!(text.contains("Vertical"), "{text}");
    assert!(!text.contains("Sequence 1"), "filtered out:\n{text}");
    assert!(
        text.contains("/ver"),
        "the query shows in the title:\n{text}"
    );

    handle_key(
        &mut app,
        &player,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    assert_eq!(app.project.active_id(), 2);
    assert!(matches!(app.mode, Mode::Normal));

    // Esc clears the filter without leaving the panel.
    let mut app = sequences_app();
    open_sequences(&mut app);
    handle_key(&mut app, &player, key('/'));
    for c in "nope".chars() {
        handle_key(&mut app, &player, key(c));
    }
    assert!(grid(&app, 100, 10).contains("no sequences match /nope"));
    handle_key(
        &mut app,
        &player,
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
    );
    assert!(matches!(app.mode, Mode::Sequences(_)));
    assert!(grid(&app, 100, 10).contains("Sequence 1"));
    assert_eq!(
        app.project.active_id(),
        1,
        "a cancelled search switches nothing"
    );
}

#[test]
fn digits_then_enter_switch_by_sequence_id() {
    let mut app = sequences_app();
    open_sequences(&mut app);
    let player = FakeMpv::new();

    handle_key(&mut app, &player, key('2'));
    assert!(app.message.contains("go to sequence #2"), "{}", app.message);
    handle_key(
        &mut app,
        &player,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    assert_eq!(app.project.active_id(), 2);
    assert!(matches!(app.mode, Mode::Normal));

    // A missing id is a notice, not a close or a switch.
    open_sequences(&mut app);
    handle_key(&mut app, &player, key('9'));
    handle_key(
        &mut app,
        &player,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    assert_eq!(app.project.active_id(), 2);
    assert!(matches!(app.mode, Mode::Sequences(_)));
    assert!(app.message.contains("no sequence #9"), "{}", app.message);

    // Moving the selection cancels the pending number and its notice; Enter
    // then switches the selected row, not the abandoned chord.
    open_sequences(&mut app);
    assert_eq!(app.project.active_id(), 2);
    app.project.select_sequence(1).unwrap();
    open_sequences(&mut app);
    handle_key(&mut app, &player, key('1'));
    handle_key(&mut app, &player, key('j'));
    assert!(
        matches!(&app.mode, Mode::Sequences(state) if state.goto.is_none()),
        "moving the cursor cancels the number chord"
    );
    assert!(!app.message.contains("go to sequence"), "{}", app.message);
    handle_key(
        &mut app,
        &player,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    assert_eq!(app.project.active_id(), 2, "Enter used the selected row");
}

#[test]
fn slash_search_matches_only_name_or_id() {
    let mut app = sequences_app();
    open_sequences(&mut app);
    let player = FakeMpv::new();
    handle_key(&mut app, &player, key('/'));
    for c in "balanced".chars() {
        handle_key(&mut app, &player, key(c));
    }
    assert!(
        grid(&app, 100, 10).contains("no sequences match /balanced"),
        "metadata must not match"
    );
    handle_key(
        &mut app,
        &player,
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
    );
    handle_key(&mut app, &player, key('/'));
    for c in "2".chars() {
        handle_key(&mut app, &player, key(c));
    }
    let text = grid(&app, 100, 10);
    assert!(text.contains("#2 Vertical"), "{text}");
    assert!(!text.contains("#1 Sequence 1"), "{text}");
}

#[test]
fn digits_switch_by_id_when_sorted_row_differs() {
    let mut p = asset_project();
    let _zeta = p.add_sequence("zeta", None, None).unwrap(); // #2
    let alpha = p.add_sequence("Alpha", None, None).unwrap(); // #3
    let beta = p.add_sequence("beta", None, None).unwrap(); // #4
    let mut app = App::new(p, temp_project_path("sequences-chord-id"));
    open_sequences(&mut app);
    let player = FakeMpv::new();
    // Sorted rows are [#3 Alpha, #4 beta, #1 Sequence 1, #2 zeta]:
    // id 4 is row 2, so a row-index implementation would pick #2.
    handle_key(&mut app, &player, key('4'));
    handle_key(
        &mut app,
        &player,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    assert_eq!(app.project.active_id(), beta);
    assert_ne!(beta, alpha, "sanity");
}

// `s` toggles the switcher like the other panel keys, but search mode types
// it into the query instead of closing.
#[test]
fn s_toggles_the_sequence_switcher() {
    let mut app = sequences_app();
    let player = FakeMpv::new();
    handle_key(&mut app, &player, key('s'));
    assert!(matches!(app.mode, Mode::Sequences(_)), "{:?}", app.mode);
    handle_key(&mut app, &player, key('s'));
    assert!(matches!(app.mode, Mode::Normal), "{:?}", app.mode);

    open_sequences(&mut app);
    handle_key(&mut app, &player, key('/'));
    handle_key(&mut app, &player, key('s'));
    let Mode::Sequences(state) = &app.mode else {
        panic!("search keeps the panel open");
    };
    assert_eq!(state.query.as_deref(), Some("s"));
}
