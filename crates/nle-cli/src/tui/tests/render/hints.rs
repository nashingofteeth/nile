use super::*;
use nle_core::Seconds;

// The keys panel reserves six inner rows (panel_heights gives it 8 with
// borders) and wraps at the inner width (78 at 80 columns) — one row of
// margin, the repo's "≲76 columns" rule. A sheet that outgrows the rows
// is silently clipped: the normal sheet had seven lines for six rows,
// and one line wrapped past the width. Count *rendered* rows, so wrapped
// prose (the effects form's description) is allowed when it still fits.
#[test]
fn every_mode_hints_fit_the_keys_panel() {
    let cases: Vec<(&str, App)> = vec![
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
                preview_off: -1.0,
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
                frames: String::new(),
                current: 30,
            });
            a
        }),
        ("fx list", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            a.mode = Mode::Fx(FxState {
                clip: 1,
                sel: 0,
                form: None,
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
            });
            a
        }),
    ];
    for (name, app) in &cases {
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
    for (width, height) in [(76u16, 24u16), (60, 30)] {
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

// Key help in a non-fx panel must come from `hints_for`, never a second
// hand-written sheet. Runs wide enough (100 columns) that hint lines render
// whole, so a panel line can be compared to its source exactly.
#[test]
fn non_fx_panels_take_key_lines_from_hints_for() {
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
    // Any line that talks about keys, so a stray cheat-sheet is caught
    // without mistaking prose ("feedback · #1") for one.
    let looks_like_keys = |line: &str| {
        let lower = line.to_lowercase();
        ["enter", "esc", "ctrl-", "tab", "letters jump", "space "]
            .iter()
            .any(|key| lower.contains(key))
    };

    let mut watch_note = App::new(asset_project(), temp_project_path("t"));
    watch_note.mode = Mode::Watch(WatchState {
        sel: 0,
        note: Some("too tight".into()),
    });
    let cases: Vec<(&str, App)> = vec![
        ("watch list", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            a.mode = Mode::Watch(WatchState { sel: 0, note: None });
            a
        }),
        ("watch note", watch_note),
        ("transition", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            a.mode = Mode::Transition(TransitionForm {
                id: 1,
                start: 2.0,
                kind: TransitionKind::Dissolve,
                frames: String::new(),
                current: 30,
            });
            a
        }),
    ];
    for (name, app) in &cases {
        let text = render_text(app);
        let hints = hints_for(app);
        for line in text.lines() {
            let line = line.trim_matches(|c| c == '│' || c == ' ');
            if line.is_empty() || !looks_like_keys(line) {
                continue;
            }
            assert!(
                hints.iter().any(|hint| hint.trim() == line),
                "[{name}] panel key line is not from hints_for: {line:?}\n{text}"
            );
        }
    }
}
