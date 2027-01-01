use super::*;

// The info tag carries the active track's base-ripple sync state. The
// default stays terse (`[v2]`); an opted-out track says so explicitly so
// toggling `a` gives immediate textual feedback even when the track is empty.
#[test]
fn info_tag_names_sync_off_for_the_active_track() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut p = asset_project();
    let overlay = p.timeline.add_track(TrackKind::Audio); // a1
    let mut app = App::new(p, temp_project_path("sync-info"));
    app.active_track = overlay;

    let draw = |app: &App| {
        let mut term = Terminal::new(TestBackend::new(100, 4)).unwrap();
        term.draw(|f| {
            render_info(
                f,
                Rect {
                    x: 0,
                    y: 0,
                    width: 100,
                    height: 4,
                },
                app,
            )
        })
        .unwrap();
        let buf = term.backend().buffer();
        (0..4)
            .flat_map(|y| (0..100).map(move |x| buf[(x, y)].symbol().to_string()))
            .collect::<String>()
    };

    let text = draw(&app);
    assert!(text.contains("[a1] "), "{text:?}");
    assert!(!text.contains("sync off"), "{text:?}");

    cmd(&mut app, "track sync 2 off");
    let text = draw(&app);
    assert!(text.contains("[a1 (sync off)] "), "{text:?}");

    app.active_track = 0;
    let text = draw(&app);
    assert!(text.contains("[v1] "), "{text:?}");
    assert!(!text.contains("sync off"), "{text:?}");

    cmd(&mut app, "track sync 2 on");
    app.active_track = overlay;
    let text = draw(&app);
    assert!(text.contains("[a1] "), "{text:?}");
    assert!(!text.contains("sync off"), "{text:?}");
}

#[test]
fn info_clip_line_carries_the_segment_span_without_unwrapping() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut app = App::new(asset_project(), temp_project_path("clip-info-span"));
    app.playhead = 1.0;
    let mut term = Terminal::new(TestBackend::new(100, 4)).unwrap();
    term.draw(|f| {
        render_info(
            f,
            Rect {
                x: 0,
                y: 0,
                width: 100,
                height: 4,
            },
            &app,
        )
    })
    .unwrap();
    let buf = term.backend().buffer();
    let text: String = (0..4)
        .flat_map(|y| (0..100).map(move |x| buf[(x, y)].symbol().to_string()))
        .collect();
    assert!(text.contains("clip #1"), "{text:?}");
    assert!(text.contains("00:00:00 – 00:03:00"), "{text:?}");
}
