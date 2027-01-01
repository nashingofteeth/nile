//! Guard the README's TUI key tables and key claims against the key handlers.
//!
//! `split`'s clap help drifted to "TUI `s`" while README named `c`; the help
//! test lives in `docs_grammar`. Here the README's TUI key tables are checked
//! against the Normal-mode key dispatch, colon rows against `COMMAND_HELP`, and
//! the live checks pin the claims most likely to be swapped.

use super::super::keys::handle_key;
use super::*;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

const README: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../README.md"));
const KEYS_SRC: &str = include_str!("../keys/mod.rs");

/// Key-table rows in the README's `## TUI` section: `(key cell, action cell)`.
fn tui_key_rows() -> Vec<(String, String)> {
    let section = README
        .split("## TUI")
        .nth(1)
        .expect("README has a TUI section");
    let section = section.split("\n## ").next().unwrap_or(section);
    let mut rows = Vec::new();
    for line in section.lines() {
        let line = line.trim();
        if !line.starts_with("| `") {
            continue;
        }
        let cells: Vec<&str> = line.split('|').map(str::trim).collect();
        if cells.len() >= 4 {
            rows.push((cells[1].to_string(), cells[2].to_string()));
        }
    }
    assert!(
        rows.len() >= 30,
        "README TUI tables parsed only {} rows",
        rows.len()
    );
    rows
}

/// Plain key characters named by backticked tokens in a key cell.
fn key_tokens(cell: &str) -> Vec<char> {
    let mut out = Vec::new();
    for (index, part) in cell.split('`').enumerate() {
        if index % 2 == 0 {
            continue;
        }
        let token = part.trim();
        if token.starts_with(':') {
            continue;
        }
        if token == "space" {
            out.push(' ');
        } else if let Some(rest) = token.strip_prefix("Ctrl-") {
            if let Some(c) = rest.chars().next() {
                out.push(c);
            }
        } else if token.contains("<N>") {
            if let Some(c) = token.chars().last() {
                out.push(c);
            }
        } else if token.chars().count() > 1 {
            let chars: Vec<char> = token.chars().collect();
            if chars[0].is_ascii_digit() {
                if let Some(&c) = chars.last() {
                    out.push(c);
                }
            } else {
                out.extend(chars);
            }
        } else if let Some(c) = token.chars().next() {
            out.push(c);
        }
    }
    out
}

fn key_source_has(ch: char, normal_src: &str) -> bool {
    if ch == '0' {
        return KEYS_SRC.contains("KeyCode::Char('0'..='9')");
    }
    normal_src.contains(&format!("KeyCode::Char('{ch}')"))
}

fn normal_mode_src() -> &'static str {
    let start = KEYS_SRC
        .find("fn normal_motion_key")
        .expect("keys/mod.rs has normal_motion_key");
    let end = KEYS_SRC
        .find("fn play_pause_key")
        .expect("keys/mod.rs has play_pause_key");
    &KEYS_SRC[start..end]
}

#[test]
fn readme_tui_key_tables_match_key_dispatch() {
    let normal_src = normal_mode_src();
    for (cell, action) in tui_key_rows() {
        let tokens = key_tokens(&cell);
        for (index, part) in cell.split('`').enumerate() {
            if index % 2 == 1 {
                let token = part.trim();
                if let Some(command) = token.strip_prefix(':') {
                    let verb = command.split_whitespace().next().unwrap_or(command);
                    assert!(
                        crate::tui::COMMAND_HELP.contains(verb),
                        "README row `{cell}` names `:{command}`, but COMMAND_HELP has no `{verb}`"
                    );
                }
            }
        }
        if tokens.is_empty() {
            assert!(cell.contains(':'), "no key parsed from `{cell}` ({action})");
            continue;
        }
        for ch in tokens {
            assert!(
                key_source_has(ch, normal_src),
                "README row `{cell}` ({action}) names key {ch:?}, but the Normal-mode handler has no arm for it"
            );
        }
        if cell.contains("Ctrl-") {
            assert!(
                KEYS_SRC.contains("KeyModifiers::CONTROL"),
                "README row `{cell}` claims a Ctrl key, but the handler has no CONTROL branch"
            );
        }
    }
}

fn row_action(rows: &[(String, String)], cell: &str) -> String {
    rows.iter()
        .find(|(key, _)| key == cell)
        .unwrap_or_else(|| panic!("README TUI key table has no `{cell}` row"))
        .1
        .clone()
}

fn app() -> App {
    let mut app = App::new(asset_project(), temp_project_path("readme-keys"));
    app.loaded = true;
    app.playhead = 1.0;
    app
}

#[test]
fn readme_tui_key_claims_match_live_handlers() {
    let rows = tui_key_rows();
    assert!(row_action(&rows, "`c`").contains("Cut/split the active track"));
    assert!(row_action(&rows, "`C`").contains("Cut every track"));
    assert!(row_action(&rows, "`s`").contains("Sequence switcher"));
    assert!(row_action(&rows, "`r`").contains("Speed command prompt"));
    assert!(row_action(&rows, "`R`").contains("Reload the project"));
    assert!(row_action(&rows, "`M`").contains("media pool"));
    assert!(row_action(&rows, "`e` / `E`").contains("extend mode"));

    let fake = FakeMpv::new();

    // `c` splits only the active track; `s` opens sequences, not split.
    let mut a = app();
    handle_key(&mut a, &fake, key('c'));
    assert_eq!(a.project.depth(), 1, "`c` must run Split");
    assert_eq!(a.project.timeline.tracks[0].segments.len(), 4);
    let mut a = app();
    handle_key(&mut a, &fake, key('s'));
    assert!(
        matches!(a.mode, Mode::Sequences(_)),
        "`s` must open the sequence switcher, not split: {:?}",
        a.mode
    );

    // `C` splits every track; `u` undoes; Ctrl-r redoes.
    let mut p = asset_project();
    let ti = p.timeline.add_track(TrackKind::Video);
    let mut clip = match p.timeline.tracks[0].segments[0].clone() {
        TimelineSegment::Clip(c) => c,
        _ => panic!("asset_project starts with a clip"),
    };
    clip.id = 99;
    p.timeline.tracks[ti].segments = vec![TimelineSegment::Clip(clip)];
    let mut a = App::new(p, temp_project_path("readme-C"));
    a.loaded = true;
    a.playhead = 1.0;
    handle_key(&mut a, &fake, key('C'));
    assert_eq!(a.project.timeline.tracks[0].segments.len(), 4);
    assert_eq!(a.project.timeline.tracks[ti].segments.len(), 2);
    handle_key(&mut a, &fake, key('u'));
    assert_eq!(a.project.depth(), 0, "`u` must undo");
    handle_key(
        &mut a,
        &fake,
        KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL),
    );
    assert_eq!(a.project.depth(), 1, "Ctrl-r must redo");

    // `r` is the speed prompt; `R` reloads.
    let mut a = app();
    handle_key(&mut a, &fake, key('r'));
    assert_eq!(a.mode, Mode::Command("speed ".to_string()));
    let mut a = app();
    handle_key(&mut a, &fake, key('R'));
    assert!(a.reload_requested, "`R` must request reload");

    // Panel and mode openers.
    for (ch, matches_mode) in [
        (
            'M',
            (|m: &Mode| matches!(m, Mode::Pool(_))) as fn(&Mode) -> bool,
        ),
        ('v', |m| matches!(m, Mode::Visual(_))),
        ('S', |m| matches!(m, Mode::Settings(_))),
        ('x', |m| matches!(m, Mode::Fx(_))),
        ('e', |m| matches!(m, Mode::Extend(_))),
    ] {
        let mut a = app();
        if ch == 'e' {
            // Extend arms at a cut; 3.0 is the clip/gap boundary.
            a.playhead = 3.0;
        }
        handle_key(&mut a, &fake, key(ch));
        assert!(
            matches_mode(&a.mode),
            "`{ch}` must open the mode its README row names: {:?}",
            a.mode
        );
    }

    // `_` inserts a gap at the playhead.
    let mut a = app();
    handle_key(&mut a, &fake, key('_'));
    assert_eq!(a.project.timeline.tracks[0].segments.len(), 5);
    assert_eq!(a.project.depth(), 1);
}
