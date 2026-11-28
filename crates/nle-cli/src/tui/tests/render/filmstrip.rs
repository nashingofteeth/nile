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
