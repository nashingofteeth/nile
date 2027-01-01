use super::*;

// Video tracks get two truecolor half-block rows; the toggle removes them.
#[test]
fn video_tracks_get_filmstrip_rows() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut app = App::new(asset_project(), temp_project_path("filmstrip-render"));
    let mut rgb = Vec::with_capacity((FILMSTRIP_COLS * FILMSTRIP_ROWS * 3) as usize);
    for row in 0..FILMSTRIP_ROWS {
        let color = if row % 2 == 0 {
            (255, 0, 0)
        } else {
            (0, 0, 255)
        };
        for _ in 0..FILMSTRIP_COLS {
            rgb.extend_from_slice(&[color.0, color.1, color.2]);
        }
    }
    let key = FilmstripKey::new(1, &Seconds::from_integer(1), &Seconds::from_integer(4));
    app.filmstrips.insert(key, Filmstrip::new(rgb).unwrap());
    app.filmstrip_enabled = true;
    app.preview_enabled = true; // the live TUI: rows wait for the extractor

    let draw = |app: &App| {
        let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
        term.draw(|f| render(f, app)).unwrap();
        term.backend().buffer().clone()
    };
    let buf = draw(&app);
    let mut found = None;
    for y in 0..24u16 {
        for x in 0..80u16 {
            let cell = &buf[(x, y)];
            if cell.symbol() == "▀" {
                found = Some((x, y, cell.fg, cell.bg));
                break;
            }
        }
        if found.is_some() {
            break;
        }
    }
    let (x, y, fg, bg) = found.expect("a filmstrip half-block");
    assert_eq!(fg, Color::Rgb(255, 0, 0), "top pixel at ({x},{y})");
    assert_eq!(bg, Color::Rgb(0, 0, 255), "bottom pixel at ({x},{y})");

    app.filmstrip_enabled = false;
    let plain = draw(&app);
    assert!(
        (0..24u16).all(|y| (0..80u16).all(|x| plain[(x, y)].symbol() != "▀")),
        "the toggle removes the strip rows"
    );
}

// Strips are only laid out while the preview can extract them; `--dump`
// stays compact even if a strip was cached.
#[test]
fn filmstrip_rows_need_the_live_preview() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut app = App::new(asset_project(), temp_project_path("filmstrip-preview-off"));
    let rgb = vec![200u8; (FILMSTRIP_COLS * FILMSTRIP_ROWS * 3) as usize];
    let key = FilmstripKey::new(1, &Seconds::from_integer(1), &Seconds::from_integer(4));
    app.filmstrips.insert(key, Filmstrip::new(rgb).unwrap());
    app.filmstrip_enabled = true;

    let draw = |app: &App| {
        let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
        term.draw(|f| render(f, app)).unwrap();
        term.backend().buffer().clone()
    };
    let no_preview = draw(&app);
    app.filmstrip_enabled = false;
    let compact = draw(&app);
    for y in 0..24u16 {
        for x in 0..80u16 {
            let (a, b) = (&no_preview[(x, y)], &compact[(x, y)]);
            assert_eq!(
                (a.symbol(), a.fg, a.bg),
                (b.symbol(), b.fg, b.bg),
                "({x},{y}) stays compact without the preview"
            );
        }
    }
}

// A wide-character title in a filmstrip text band must occupy its exact
// cells: continuation cells are skipped when spans are built, so the hard
// cut dividers drawn underneath stay on the quantizer's columns.
#[test]
fn wide_text_band_keeps_filmstrip_dividers_on_marker_col() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::widgets::Block;
    let mut p = asset_project();
    let a = p.media[0].id;
    let clip = |id| {
        TimelineSegment::Clip(Clip {
            id,
            asset: a,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(2),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    p.timeline.tracks[0].segments = vec![
        clip(1),
        TimelineSegment::Text(nle_core::timeline::TextSegment {
            id: 2,
            duration: Seconds::from_integer(2),
            text: "日本語テスト".into(),
            style: nle_core::timeline::TextStyle::default(),
        }),
        clip(3),
    ];
    let mut app = App::new(p, temp_project_path("wide-filmstrip"));
    app.loaded = true;
    app.filmstrip_enabled = true;
    app.preview_enabled = true;
    app.playhead = 4.0;
    let width = 60u16;
    let rect = Rect {
        x: 0,
        y: 0,
        width,
        height: 8,
    };
    let mut term = Terminal::new(TestBackend::new(width, 8)).unwrap();
    term.draw(|f| render_timeline(f, rect, &app)).unwrap();
    let buf = term.backend().buffer().clone();
    let inner = Block::bordered().inner(rect);
    let total = app.total();
    let cut_col = |cut: f64| inner.x + marker_col(cut, total, inner.width);
    let mut want = vec![cut_col(2.0), cut_col(4.0)];
    want.sort_unstable();
    for y in 2..6u16 {
        let divider_cols: Vec<u16> = (0..width)
            .filter(|&x| buf[(x, y)].symbol() == "▏")
            .collect();
        assert_eq!(
            divider_cols,
            want,
            "filmstrip row {y} dividers stay on their cut columns:\n{}",
            grid(&buf)
        );
    }
}

// When the viewport starts inside a band segment there is no divider at
// column zero, so the band must still start there instead of leaving a gap.
#[test]
fn panned_text_band_keeps_its_first_visible_cell() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::widgets::Block;
    let mut p = asset_project();
    let a = p.media[0].id;
    let clip = |id| {
        TimelineSegment::Clip(Clip {
            id,
            asset: a,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(2),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    p.timeline.tracks[0].segments = vec![
        clip(1),
        TimelineSegment::Text(nle_core::timeline::TextSegment {
            id: 2,
            duration: Seconds::from_integer(2),
            text: "日本語テスト".into(),
            style: nle_core::timeline::TextStyle::default(),
        }),
        clip(3),
    ];
    let mut app = App::new(p, temp_project_path("panned-filmstrip"));
    app.loaded = true;
    app.filmstrip_enabled = true;
    app.preview_enabled = true;
    app.playhead = 4.0;
    app.timeline_view.zoom = 3.0; // span 2 s
    app.timeline_view.start = 2.2; // inside the text segment [2, 4)
    let width = 60u16;
    let rect = Rect {
        x: 0,
        y: 0,
        width,
        height: 8,
    };
    let mut term = Terminal::new(TestBackend::new(width, 8)).unwrap();
    term.draw(|f| render_timeline(f, rect, &app)).unwrap();
    let buf = term.backend().buffer().clone();
    let inner = Block::bordered().inner(rect);
    for y in 2..6u16 {
        assert_eq!(
            buf[(inner.x, y)].bg,
            Color::Green,
            "filmstrip row {y} keeps the band at column 0:\n{}",
            grid(&buf)
        );
    }
    assert_eq!(
        buf[(inner.x, 2)].symbol(),
        "日",
        "the first visible label glyph starts at column 0:\n{}",
        grid(&buf)
    );
    let view = app.timeline_viewport(inner.width);
    let cut_x = inner.x + view.col(4.0, inner.width);
    for y in 2..6u16 {
        let divider_cols: Vec<u16> = (0..width)
            .filter(|&x| buf[(x, y)].symbol() == "▏")
            .collect();
        assert_eq!(
            divider_cols,
            vec![cut_x],
            "filmstrip row {y} divider stays on the cut column:\n{}",
            grid(&buf)
        );
    }
    let marker_cols: Vec<u16> = (0..width)
        .filter(|&x| buf[(x, 6)].symbol() == "▏")
        .collect();
    assert_eq!(
        marker_cols,
        vec![cut_x],
        "the marker row shares the cut column:\n{}",
        grid(&buf)
    );
}
