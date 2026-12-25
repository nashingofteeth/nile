//! The read-only history panel: snapshot, rows, keys and the status tag.

use std::io::BufReader;
use std::os::unix::net::UnixListener;

use nle_core::edit::{History, split, trim_out};
use nle_core::timeline::TrackKind;
use nle_core::{Action, HistoryEntryState};
use nle_protocol::{Call, Handler, Hello, Reply, RpcError, Server};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

use super::super::history::{history_sel, open_history, refresh_history, set_sel};
use super::super::keys::handle_key;
use super::super::panels::history::render_history;
use super::*;
use crate::session::Session;

fn history_app() -> App {
    let mut p = asset_project();
    let mut h = History::default();
    h.set_actor(nle_core::Actor::Analysis("detector".into()));
    let batch = split(&p, 1.0).expect("split");
    h.apply(&mut p, batch, 30).expect("record split");
    let batch = trim_out(&p, 2.0).expect("trim");
    h.apply(&mut p, batch, 45).expect("record trim");
    h.undo(&mut p).expect("leave one redo");
    App::with_session(Session::from_history(
        p,
        h,
        temp_project_path("history-panel"),
    ))
}

/// The cursor the panel actually stores. `history_sel` re-clamps for display,
/// so a clamp bug would hide there; these assertions read the raw field.
fn stored_sel(app: &App) -> usize {
    match &app.mode {
        Mode::History(state) => state.sel,
        other => panic!("not in the history panel: {other:?}"),
    }
}

fn grid(app: &App, width: u16, height: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
    term.draw(|f| render_history(f, f.area(), app)).unwrap();
    let buf = term.backend().buffer();
    (0..height)
        .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_panel_shows_markers_age_actor_state_and_the_now_divider() {
    let mut app = history_app();
    open_history(&mut app);
    assert!(matches!(app.mode, Mode::History(_)));
    assert_eq!(app.message, "history: 2 entries");

    let text = grid(&app, 100, 12);
    assert!(text.contains("history"), "{text}");
    assert!(
        text.contains("● #1"),
        "applied marker and position:\n{text}"
    );
    assert!(text.contains("○ #1"), "redo marker and position:\n{text}");
    assert!(text.contains("done"), "{text}");
    assert!(text.contains("redo"), "{text}");
    assert!(text.contains("0s"), "the relative age:\n{text}");
    assert!(
        text.contains("analysis:detector"),
        "the actor label:\n{text}"
    );
    assert!(text.contains("split"), "the applied description:\n{text}");
    assert!(text.contains("trim out"), "the redo description:\n{text}");
    let divider = text.find("── now ──").expect("now divider");
    let done = text.find("● #1").expect("applied row");
    let redo = text.find("○ #1").expect("redo row");
    assert!(done < divider && divider < redo, "{text}");
}

#[test]
fn the_command_line_opens_the_panel_under_either_spelling() {
    let mut app = history_app();
    let notice = cmd(&mut app, "history");
    assert!(matches!(app.mode, Mode::History(_)), "{notice}");
    assert_eq!(notice, "history: 2 entries");

    let player = FakeMpv::new();
    handle_key(&mut app, &player, key('q'));
    let notice = cmd(&mut app, "hist");
    assert!(matches!(app.mode, Mode::History(_)), "{notice}");
}

#[test]
fn the_status_row_says_history() {
    let mut app = history_app();
    open_history(&mut app);
    assert!(status_row(&app).contains("HISTORY"), "{}", status_row(&app));
}

#[test]
fn jk_moves_and_the_ends_keys_reach_the_last_row() {
    let mut app = history_app();
    open_history(&mut app);
    let player = FakeMpv::new();

    handle_key(&mut app, &player, key('j'));
    assert_eq!(stored_sel(&app), 1);
    handle_key(&mut app, &player, key('j'));
    assert_eq!(stored_sel(&app), 1, "stored cursor clamped at the last row");
    handle_key(&mut app, &player, key('g'));
    assert_eq!(stored_sel(&app), 0);
    handle_key(&mut app, &player, key('G'));
    assert_eq!(stored_sel(&app), 1);
    handle_key(&mut app, &player, key('k'));
    assert_eq!(stored_sel(&app), 0);
    assert_eq!(history_sel(&app), Some(0));
}

#[test]
fn r_refreshes_the_snapshot_and_q_closes() {
    let mut app = history_app();
    open_history(&mut app);
    let player = FakeMpv::new();

    // A live edit clears the redo half; `r` shows the new stack.
    app.project
        .apply_action(
            &Action::TrackAdd {
                kind: TrackKind::Video,
            },
            0.0,
        )
        .expect("track add");
    handle_key(&mut app, &player, key('r'));
    let Mode::History(state) = &app.mode else {
        panic!("the panel stays open");
    };
    assert_eq!(state.entries.len(), 2, "split + track add, no redo");
    assert_eq!(state.sel, 0, "the stored cursor stayed in range");
    assert!(
        state
            .entries
            .iter()
            .all(|e| e.state == HistoryEntryState::Done)
    );

    handle_key(&mut app, &player, key('q'));
    assert!(matches!(app.mode, Mode::Normal));
    assert_eq!(app.message, "timeline");
}

#[test]
fn refresh_keeps_the_cursor_in_range() {
    let mut app = history_app();
    open_history(&mut app);
    set_sel(&mut app, 1);
    assert_eq!(stored_sel(&app), 1);
    app.project
        .apply_action(
            &Action::TrackAdd {
                kind: TrackKind::Video,
            },
            0.0,
        )
        .expect("track add");
    refresh_history(&mut app).expect("refresh");
    assert_eq!(stored_sel(&app), 1, "two rows remain");
}

#[test]
fn refresh_clamps_the_stored_cursor_when_the_log_shrinks() {
    let mut app = history_app();
    open_history(&mut app);
    set_sel(&mut app, 1);
    assert_eq!(stored_sel(&app), 1);

    // A whole-stack reset (regeneration does this) leaves nothing to select.
    app.project
        .document_mut()
        .expect("direct session")
        .set_history(History::default());
    refresh_history(&mut app).expect("refresh");
    let Mode::History(state) = &app.mode else {
        panic!("the panel stays open");
    };
    assert!(state.entries.is_empty(), "{:?}", state.entries);
    assert_eq!(state.sel, 0, "the stored cursor shrank with the log");
}

#[test]
fn a_short_panel_renders_without_panicking() {
    let mut app = history_app();
    open_history(&mut app);
    let text = grid(&app, 24, 3);
    assert!(text.contains('●'), "{text}");
}

struct FakeRemote {
    project: nle_core::Project,
}

impl Handler for FakeRemote {
    fn handle(&mut self, call: &Call) -> Result<Reply, RpcError> {
        match call {
            Call::Hello => Ok(Reply::Hello(Hello::new(0, 0, 1))),
            Call::ProjectShow => Ok(Reply::Project(self.project.clone())),
            other => Err(RpcError::method_not_found(other.method())),
        }
    }
}

#[test]
fn a_remote_session_refuses_the_local_history_panel() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("t.json");
    let project = asset_project();
    project.save(&path).expect("save");
    let socket = nle_store::state::session_socket_path(&path);
    std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
    let listener = UnixListener::bind(&socket).expect("bind");
    let serve = std::thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        let reader = stream.try_clone().expect("clone");
        let mut server = Server::new(BufReader::new(reader), stream, FakeRemote { project });
        let _ = server.serve();
    });

    let mut app = App::with_session(Session::open(&path).expect("remote session"));
    assert!(app.project.is_remote());
    open_history(&mut app);
    assert!(matches!(app.mode, Mode::Normal));
    assert!(
        app.message.contains("direct session"),
        "the refusal names the reason: {}",
        app.message
    );

    drop(app);
    let _ = serve.join();
}
