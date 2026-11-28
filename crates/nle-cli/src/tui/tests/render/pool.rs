use super::*;

// The pool's asset list scrolls its viewport so the selected row stays
// visible once there are more assets than fit (a stateless `List` always
// draws from row 0 and lets the highlight walk off the bottom).
#[test]
fn pool_list_scrolls_to_keep_the_selection_visible() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut p = asset_project();
    let probe = p.asset(1).unwrap().probe.clone();
    for i in 2..=20 {
        p.add_asset(format!("/media/a{i}.mp4").into(), probe.clone())
            .expect("asset");
    }
    let mut app = App::new(p, temp_project_path("t"));
    open_pool_mode(&mut app, 19); // the last asset, far past a short pane
    let mut term = Terminal::new(TestBackend::new(60, 8)).unwrap();
    term.draw(|f| render_pool(f, f.area(), &app)).unwrap();
    let buf = term.backend().buffer().clone();
    let text: String = (0..8u16)
        .map(|y| (0..60u16).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        text.contains("a20.mp4"),
        "selected row must be visible:\n{text}"
    );
    assert!(
        !text.contains("a2.mp4"),
        "list scrolled, early rows gone:\n{text}"
    );
}

// While the pool is open the timeline panel is the asset's own strip and
// marker (the preview clock) — playing, paused or ended. The project and
// its insert cursor return only on close.
#[test]
fn pool_strip_replaces_the_timeline_while_the_pool_is_open() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut p = asset_project();
    let probe = p.asset(1).unwrap().probe.clone(); // 10 s, 30 fps
    p.add_asset("/media/pooled.mp4".into(), probe)
        .expect("asset");
    let mut app = App::new(p, temp_project_path("t"));
    open_pool_mode(&mut app, 1); // index 1, id 2 (not the first asset)
    set_pool_pos(&mut app, 5.0); // halfway through the 10 s asset
    app.paused = true;

    let draw = |app: &App| {
        let mut term = Terminal::new(TestBackend::new(40, 6)).unwrap();
        term.draw(|f| render_timeline(f, f.area(), app)).unwrap();
        let buf = term.backend().buffer().clone();
        let text = (0..6u16)
            .map(|y| (0..40u16).map(|x| buf[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        (text, buf)
    };

    // Paused: the asset strip, so the pool preview and its clock are
    // what the panel describes.
    let (paused, buf) = draw(&app);
    assert!(
        paused.contains("pooled.mp4"),
        "paused shows the asset:\n{paused}"
    );
    assert!(
        !paused.contains("red.mp4"),
        "the project is replaced:\n{paused}"
    );
    // Inner width 38 (40 − borders); 5/10 of it → column 1 + 19, row 2.
    let want = 1 + marker_col(5.0, 10.0, 38) as usize;
    assert_eq!(
        buf[(want as u16, 2u16)].symbol(),
        "▏",
        "marker follows the preview clock:\n{paused}"
    );

    // Playing and at EOF it stays the asset strip.
    app.paused = false;
    let (playing, _) = draw(&app);
    assert!(
        playing.contains("pooled.mp4"),
        "playing shows the asset:\n{playing}"
    );
    app.eof = true;
    let (ended, _) = draw(&app);
    assert!(
        ended.contains("pooled.mp4"),
        "EOF keeps the asset:\n{ended}"
    );
    assert!(
        !ended.contains("red.mp4"),
        "the project waits for close:\n{ended}"
    );
}

#[test]
fn pool_draws_keyframe_ticks_and_a_thumbnail() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut app = App::new(asset_project(), temp_project_path("pool-preview"));
    app.loaded = true;
    open_pool_mode(&mut app, 0);
    app.keyframes.insert(1, vec![2.0, 4.0]);
    app.pool_marks.insert(
        1,
        PoolMarks {
            in_at: Some(1.5),
            out_at: Some(5.0),
        },
    );
    app.thumbnails.insert(
        1,
        Thumbnail::new(vec![
            255;
            (crate::thumbnails::THUMB_WIDTH * crate::thumbnails::THUMB_HEIGHT * 3)
                as usize
        ])
        .unwrap(),
    );

    // The strip marker row shows both keyframe ticks.
    let st = PoolState {
        sel: 0,
        pos: 1.0,
        resume: 0.0,
    };
    let mut term = Terminal::new(TestBackend::new(60, 4)).unwrap();
    term.draw(|f| render_pool_strip(f, f.area(), &app, &st))
        .unwrap();
    let buf = term.backend().buffer();
    let strip: String = (0..4)
        .flat_map(|y| (0..60).map(move |x| buf[(x, y)].symbol()))
        .collect();
    assert_eq!(strip.matches('·').count(), 2, "{strip}");
    assert!(strip.contains('[') && strip.contains(']'), "{strip}");

    // The metadata pane renders the cached frame as half-blocks.
    let mut term = Terminal::new(TestBackend::new(100, 20)).unwrap();
    term.draw(|f| render_pool(f, f.area(), &app)).unwrap();
    let buf = term.backend().buffer();
    let text: String = (0..20)
        .flat_map(|y| (0..100).map(move |x| buf[(x, y)].symbol()))
        .collect();
    assert!(text.contains('▀'), "thumbnail half-blocks missing:\n{text}");
    assert!(text.contains("keys   2"), "keyframe count missing:\n{text}");
    assert!(
        text.contains("marks  1.500 – 5.000s"),
        "source range missing:\n{text}"
    );
}

// Metadata pane formats the stored probe (no re-probe).
#[test]
fn asset_metadata_lists_streams() {
    let p = asset_project();
    let a = p.asset(1).unwrap();
    let md = asset_metadata(a).join("\n");
    assert!(md.contains("red.mp4"), "{md}");
    assert!(md.contains("320×240"), "{md}");
    assert!(md.contains("h264"), "{md}");
    assert!(md.contains("30/1"), "{md}");
}

// The pool renders list + metadata without panicking.
#[test]
fn media_pool_renders() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut p = asset_project();
    // A second asset so list index (1) differs from asset id (2).
    p.add_asset("/media/blue.mp4".into(), p.asset(1).unwrap().probe.clone())
        .expect("asset");
    let mut app = App::new(p, temp_project_path("t"));
    open_pool_mode(&mut app, 1); // second row

    let mut term = Terminal::new(TestBackend::new(60, 20)).unwrap();
    term.draw(|f| render(f, &app)).unwrap();
    let buf = term.backend().buffer().clone();
    let text: String = (0..20)
        .map(|y| {
            (0..60)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("media pool"), "{text}");
    assert!(text.contains("red.mp4"), "{text}");

    // The highlighted (cyan-bg) POOL row must hold the SECOND asset
    // (blue), not the first — index-based, not id-based. Find the pool
    // block by its title row first.
    let title_y = (0..20u16)
        .find(|&y| {
            let row: String = (0..60).map(|x| buf[(x, y)].symbol().to_string()).collect();
            row.contains("media pool")
        })
        .expect("pool title present");
    let cyan_pool_row = (title_y..20u16).find(|&y| (0..60).any(|x| buf[(x, y)].bg == Color::Cyan));
    let row: String = cyan_pool_row
        .map(|y| (0..60).map(|x| buf[(x, y)].symbol().to_string()).collect())
        .unwrap_or_default();
    assert!(
        row.contains("blue.mp4"),
        "highlight on the selected row: {row:?}"
    );
    assert!(!row.contains("red.mp4"), "not the first row: {row:?}");
}
