use super::*;
use nle_core::Seconds;

use crate::tui::keys::crop_keys::open_key_form;
use crate::tui::state::{IntentComposer, IntentComposerKind, MarkerComposer};

// The keys panel reserves six inner rows (panel_heights gives it 8 with
// borders) and wraps at the inner width (78 at 80 columns) — one row of
// margin, the repo's "≲76 columns" rule. A sheet that needs more rows is
// dropped whole (never clipped), so each case below must also fit the six
// rows and the per-line ceiling. Count *rendered* rows, so wrapped prose
// (the effects form's description) is allowed when it still fits.

/// One app per mode/panel that owns a hint sheet, shared by the width test,
/// the 100x30 render test and the single-source guard.
fn mode_hint_cases() -> Vec<(&'static str, App)> {
    let mut cases: Vec<(&'static str, App)> = vec![
        ("normal", App::new(asset_project(), temp_project_path("t"))),
        ("visual", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            a.mode = Mode::Visual(VisualState {
                track: 0,
                anchor: 0,
                cursor: 0,
            });
            a
        }),
        ("command", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            a.mode = Mode::Command("x".into());
            a
        }),
        ("extend", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            a.mode = Mode::Extend(ExtendState {
                track: 0,
                armed: Armed::Clip { id: 1, head: false },
                edge_pos: 3.0,
                ripple: false,
                lo: 0.0,
                hi: Some(9.0),
                mat: None,
                preview_off: Seconds::from_integer(-1),
                preview_speed: Seconds::from_integer(1),
            });
            a
        }),
        ("pool", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            open_pool_mode(&mut a, 0);
            a
        }),
        ("transition", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            a.mode = Mode::Transition(TransitionForm {
                id: 1,
                start: 2.0,
                kind: TransitionKind::Dissolve,
                current_kind: TransitionKind::Dissolve,
                color: "white".into(),
                frames: String::new(),
                rate: String::new(),
                current: 30,
                focus: TransitionFocus::Frames,
            });
            a
        }),
        ("fx form", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            let effect = Effect::Crop {
                x: 0.0,
                y: 0.0,
                w: 100.0 - 0.0 - 0.0,
                h: 100.0 - 0.0 - 0.0,
                keys: Vec::new(),
                origin: Seconds::from_integer(0),
            };
            a.mode = Mode::Fx(FxState {
                clip: 1,
                sel: 0,
                form: Some(form_for_effect(&effect, 0)),
            });
            a
        }),
        ("sequences", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            a.mode = Mode::Sequences(SequencesState {
                rows: Vec::new(),
                sel: 0,
                query: None,
                goto: None,
            });
            a
        }),
        ("settings", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            a.mode = Mode::Settings(SettingsState { sel: 0 });
            a
        }),
        ("markers list", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            a.mode = Mode::Markers(MarkersState {
                sel: None,
                composer: None,
            });
            a
        }),
        ("marker composer", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            a.mode = Mode::Markers(MarkersState {
                sel: None,
                composer: Some(MarkerComposer::New {
                    at: 1.0,
                    text: "too tight".into(),
                }),
            });
            a
        }),
        ("transcript", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            a.mode = Mode::Transcript(TranscriptState {
                hash: String::new(),
                transcript: nle_core::Transcript::new(1, Vec::new()),
                cursor: 0,
                anchor: None,
                track: 0,
            });
            a
        }),
        ("history", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            a.mode = Mode::History(HistoryState {
                sequence: 1,
                entries: Vec::new(),
                sel: 0,
            });
            a
        }),
        ("jobs", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            a.mode = Mode::Jobs(JobsState { sel: 0 });
            a
        }),
        ("intents", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            a.mode = Mode::Intents(IntentsState::default());
            a
        }),
        ("intents composer", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            a.mode = Mode::Intents(IntentsState {
                composer: Some(IntentComposer {
                    id: 1,
                    kind: IntentComposerKind::Note,
                    text: "needs a tighter cut".into(),
                }),
                ..Default::default()
            });
            a
        }),
        ("intents reject composer", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            a.mode = Mode::Intents(IntentsState {
                composer: Some(IntentComposer {
                    id: 2,
                    kind: IntentComposerKind::Reject,
                    text: "wrong take".into(),
                }),
                ..Default::default()
            });
            a
        }),
        ("crop keys", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            set_effects(
                &mut a,
                1,
                vec![Effect::Crop {
                    x: 0.0,
                    y: 0.0,
                    w: 100.0,
                    h: 100.0,
                    keys: Vec::new(),
                    origin: Seconds::from_integer(0),
                }],
            );
            a.mode = Mode::EffectKeys(EffectKeysState {
                clip: 1,
                effect: 0,
                sel: 0,
            });
            a
        }),
        ("crop key form", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            set_effects(
                &mut a,
                1,
                vec![Effect::Crop {
                    x: 0.0,
                    y: 0.0,
                    w: 100.0,
                    h: 100.0,
                    keys: Vec::new(),
                    origin: Seconds::from_integer(0),
                }],
            );
            open_key_form(&mut a, 1, 0, None, 0);
            a
        }),
    ];

    // A populated fx list: its effect row is data, not a key legend.
    let mut fx_list = App::new(asset_project(), temp_project_path("t"));
    set_effects(
        &mut fx_list,
        1,
        vec![Effect::Crop {
            x: 10.0,
            y: 10.0,
            w: 100.0 - 10.0 - 10.0,
            h: 100.0 - 10.0 - 10.0,
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        }],
    );
    fx_list.mode = Mode::Fx(FxState {
        clip: 1,
        sel: 0,
        form: None,
    });
    cases.push(("fx list", fx_list));

    let mut fx_empty = App::new(asset_project(), temp_project_path("t"));
    fx_empty.mode = Mode::Fx(FxState {
        clip: 2,
        sel: 0,
        form: None,
    });
    cases.push(("fx empty", fx_empty));

    let mut fx_gone = App::new(asset_project(), temp_project_path("t"));
    fx_gone.mode = Mode::Fx(FxState {
        clip: 999,
        sel: 0,
        form: None,
    });
    cases.push(("fx gone", fx_gone));

    cases
}

#[test]
fn every_mode_hints_fit_the_keys_panel() {
    for (name, app) in &mode_hint_cases() {
        // The ceiling is per line: the panel's inner width is 78 at 80
        // columns, and the repo rule is one column of margin (≲76). A line
        // over it wraps, pushing rows past the six the panel reserves.
        for line in hints_for(app) {
            assert!(
                line.chars().count() <= 76,
                "[{name}] {} columns: {line:?}",
                line.chars().count()
            );
        }
        let rows: usize = hints_for(app)
            .iter()
            .map(|l| l.chars().count().div_ceil(76))
            .sum();
        assert!(rows <= 6, "[{name}] {rows} rendered rows");
    }
    // At the default 24-row terminal the panel really is six inner rows:
    // if this changes, the ceiling above must follow.
    let (_, keys_h, _) = panel_heights(3, 0, 0, 80, 24, &["x"; 6]);
    assert_eq!(keys_h, 8, "six inner rows for the hint sheet");
}

// Every sheet renders whole at 100x30 — in the keys panel, or inside the fx
// form body where the bottom sheet is suppressed.
#[test]
fn every_mode_hints_render_at_100x30() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    for (name, app) in mode_hint_cases() {
        let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
        term.draw(|f| render(f, &app)).unwrap();
        let buf = term.backend().buffer().clone();
        let text: String = (0..30)
            .map(|y| {
                (0..100)
                    .map(|x| buf[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        for hint in hints_for(&app) {
            assert!(
                text.contains(hint),
                "[{name}] hint missing at 100x30: {hint:?}\n{text}"
            );
        }
    }
}

// The bottom panels: a keys cheat-sheet and a dedicated notice panel.
#[test]
fn hints_and_notice_panels_render() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let render_text = |app: &App| {
        let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
        term.draw(|f| render(f, app)).unwrap();
        let buf = term.backend().buffer().clone();
        (0..24)
            .map(|y| {
                (0..80)
                    .map(|x| buf[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    // Normal mode: the cheat-sheet and a separate notice panel.
    let mut app = App::new(asset_project(), temp_project_path("t"));
    app.set_message("extend tail of clip #1 (absorbed gap)");
    let text = render_text(&app);
    assert!(text.contains("keys"), "keys panel title: {text}");
    assert!(text.contains("message"), "message panel title: {text}");
    assert!(text.contains("edit"), "cheat-sheet present: {text}");
    assert!(text.contains("absorbed gap"), "notice shown: {text}");

    // Pool mode: the pool hint line replaces the timeline sheet.
    open_pool_mode(&mut app, 0);
    let text = render_text(&app);
    assert!(text.contains("media pool"), "{text}");
    assert!(text.contains("enter insert"), "{text}");
}

// A narrow terminal must show the whole hint sheet or no keys panel at all —
// never a silently clipped one. `render_hints` wraps at the real inner width,
// so the height budget has to account for that width. The message panel stays.
#[test]
fn narrow_terminals_drop_the_keys_panel_instead_of_clipping_it() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let render_text = |app: &App, width: u16, height: u16| {
        let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
        term.draw(|f| render(f, app)).unwrap();
        let buf = term.backend().buffer().clone();
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| buf[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let visible = |text: &str, app: &App, label: &str| {
        assert!(text.contains("message"), "[{label}] message panel: {text}");
        if !text.contains(" keys ") {
            return;
        }
        // A visible panel must carry every hint's tail; a wrapped line that
        // overran the reserved rows loses its last words.
        for hint in hints_for(app) {
            let tail = hint.rsplit(' ').next().unwrap_or(hint);
            assert!(
                text.contains(tail),
                "[{label}] clipped hint {hint:?} (missing {tail:?}):\n{text}"
            );
        }
    };

    let app = App::new(asset_project(), temp_project_path("narrow"));
    for (width, height) in [(76u16, 24u16), (60, 30), (60, 18)] {
        let text = render_text(&app, width, height);
        visible(&text, &app, &format!("{width}x{height}"));
        assert!(
            !text.contains(" keys "),
            "[{width}x{height}] the sheet does not fit, so the panel must drop:\n{text}"
        );
    }
    // The default 80x24 still fits the whole normal sheet.
    let text = render_text(&app, 80, 24);
    assert!(text.contains(" keys "), "80x24 keeps the sheet:\n{text}");
    for hint in hints_for(&app) {
        assert!(
            text.contains(hint),
            "80x24 is not clipped: {hint:?}\n{text}"
        );
    }
}

// Key help in any panel must come from `hints_for`, never a second
// hand-written sheet. Runs wide enough (100 columns) that hint lines render
// whole, skips the keys/message panels (they *are* the source), and ignores
// data rows (effect rows, history rows, …). The token test deliberately
// catches single-letter legends like "c crop" and "a adds one" as well as
// "esc to close".
#[test]
fn panels_take_key_lines_from_hints_for() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let render_text = |app: &App| {
        let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
        term.draw(|f| render(f, app)).unwrap();
        let buf = term.backend().buffer().clone();
        (0..30)
            .map(|y| {
                (0..100)
                    .map(|x| buf[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    // The keys and message panels are the source itself; drop their boxes.
    let panel_lines = |text: &str| -> Vec<String> {
        let lines: Vec<&str> = text.lines().collect();
        let mut skip = vec![false; lines.len()];
        let mut i = 0;
        while i < lines.len() {
            if lines[i].contains("┌ keys ") || lines[i].contains("┌ message ") {
                let mut j = i;
                while j < lines.len() {
                    skip[j] = true;
                    if lines[j].contains('└') {
                        break;
                    }
                    j += 1;
                }
                i = j + 1;
                continue;
            }
            i += 1;
        }
        lines
            .iter()
            .enumerate()
            .filter(|(i, _)| *i > 0 && !skip[*i])
            .map(|(_, line)| line.trim_matches(|c| c == '│' || c == ' ').to_string())
            .filter(|line| !line.is_empty())
            .collect()
    };

    let key_like = |line: &str| {
        let lower = line.to_lowercase();
        const WORDS: &[&str] = &[
            "enter",
            "esc",
            "ctrl-",
            "tab",
            "space",
            "letters jump",
            "jump",
            "select",
            "close",
            "cancel",
            "applies",
            "save",
            "adds",
            "drop",
            "clear",
            "undo",
            "redo",
            "reload",
            "cycle",
            "switch",
            "approve",
            "skip",
            "reject",
            "refresh",
            "derive",
            "regenerate",
            "insert",
            "move",
            "quit",
        ];
        if WORDS.iter().any(|word| lower.contains(word)) {
            return true;
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        // Slash chords: j/k, t/T, p/P, i/o.
        if words
            .iter()
            .any(|word| word.len() <= 3 && word.contains('/'))
        {
            return true;
        }
        // Single-letter legends: "c crop", "a adds one", "q close".
        words.windows(2).any(|pair| {
            pair[0].chars().count() == 1
                && pair[0].chars().all(|c| c.is_ascii_alphabetic())
                && pair[1]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic())
        })
    };
    // Panel prose that names no key. Listed so the allowed shape is explicit.
    let prose = [
        "no notes yet",
        "no effects yet",
        "the clip is gone",
        "no sequences",
    ];
    // Effect/history/job rows and marker rows are data, not legends.
    let data_row = |line: &str| {
        line.chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit() || matches!(c, '#' | '>' | '●' | '○' | '·'))
    };

    for (name, app) in mode_hint_cases() {
        let text = render_text(&app);
        let hints = hints_for(&app);
        for line in panel_lines(&text) {
            if data_row(&line) || prose.contains(&line.as_str()) || !key_like(&line) {
                continue;
            }
            assert!(
                hints.iter().any(|hint| hint.trim() == line),
                "[{name}] panel key line is not from hints_for: {line:?}\n{text}"
            );
        }
    }
}

// The Command sheet is a cheat-sheet: a name it advertises must parse. The
// sheet used to say `:edl`, which the `:` parser rejects (only `:edl-import`
// exists).
#[test]
fn the_command_sheet_names_only_accepted_commands() {
    let mut app = App::new(asset_project(), temp_project_path("cmd-hints"));
    app.mode = Mode::Command(String::new());
    let sheet = hints_for(&app).join("\n");
    assert!(sheet.contains(":split-all"), "{sheet}");
    assert!(sheet.contains(":edl-import"), "{sheet}");
    assert!(
        !sheet.contains(":edl|") && !sheet.contains(":edl "),
        "no bare `:edl` (the parser rejects it): {sheet}"
    );
}

// The message panel has one inner row; a notice longer than the panel must
// say it was cut, not stop mid-word as if that were the whole message.
#[test]
fn a_long_message_is_elided_in_the_narrow_panel() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut app = App::new(asset_project(), temp_project_path("narrow-message"));
    app.loaded = true; // no "… loading" status row to satisfy the assert
    app.message = "playhead is in a gap — clip start/end needs a clip under the cursor".into();
    let mut term = Terminal::new(TestBackend::new(50, 18)).unwrap();
    term.draw(|f| render(f, &app)).unwrap();
    let buf = term.backend().buffer().clone();
    let text: String = (0..18)
        .map(|y| {
            (0..50)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    let message = text
        .lines()
        .find(|line| line.contains("playhead is in a gap"))
        .expect("the message row");
    assert!(
        message.contains('…'),
        "the cut is marked on the message row:\n{text}"
    );
    assert!(
        !message.contains("cursor"),
        "the tail is not silently squeezed in:\n{text}"
    );
}

// The swapped keys must be advertised by the same hints_for source the
// panels render — a stale legend is a keymap bug even when the handler moved.
#[test]
fn marker_and_pool_hints_name_current_swapped_keys() {
    let mut markers = App::new(asset_project(), temp_project_path("hint-markers"));
    markers.mode = Mode::Markers(MarkersState {
        sel: None,
        composer: None,
    });
    let text = hints_for(&markers).join(" ");
    assert!(text.contains("]/[ next/prev"), "{text}");
    assert!(text.contains("m/q close"), "{text}");
    assert!(!text.contains("}/{"), "{text}");

    let mut pool = App::new(asset_project(), temp_project_path("hint-pool"));
    pool.mode = Mode::Pool(PoolState {
        sel: 0,
        pos: 0.0,
        resume: 0.0,
    });
    let text = hints_for(&pool).join(" ");
    assert!(text.contains("M/esc close"), "{text}");
    assert!(!text.contains("m/esc close"), "{text}");
}
