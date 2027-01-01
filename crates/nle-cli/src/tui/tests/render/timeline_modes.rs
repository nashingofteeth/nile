use super::*;

// Render test: extend mode overlays the project timeline — the track
// row is the clips (not a source strip) with the playhead notched, and
// the marker row carries the dim material extent, the yellow workable
// span, and the playhead.
#[test]
fn extend_overlays_the_timeline() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    let p = asset_project(); // C1 [0..3) src1..4, gap [3..5), C2 [5..7) src0..2
    let plan = plan_for_armed(&p, Armed::Clip { id: 1, head: false }, 3.0, 0).unwrap();
    assert_eq!((plan.lo, plan.hi), (0.0, Some(9.0)));
    assert_eq!(plan.mat, Some((-1.0, 9.0)));

    let mut app = App::new(p, temp_project_path("t"));
    app.playhead = 1.0; // roamed off the armed edge (3.0)
    app.mode = Mode::Extend(ExtendState {
        track: 0,
        armed: plan.armed,
        edge_pos: plan.edge_pos,
        ripple: false,
        lo: plan.lo,
        hi: plan.hi,
        mat: plan.mat,
        preview_off: Seconds::from_integer(2),
        preview_speed: Seconds::from_integer(1),
    });

    let mut term = Terminal::new(TestBackend::new(60, 4)).unwrap();
    let area = Rect {
        x: 0,
        y: 0,
        width: 60,
        height: 4,
    };
    term.draw(|f| render_timeline(f, area, &app)).unwrap();
    let buf = term.backend().buffer().clone();
    let sym = |x: u16, y: u16| -> (String, Color, Color) {
        let c = &buf[(x, y)];
        (c.symbol().to_string(), c.fg, c.bg)
    };

    // Track row is the project timeline: cyan clip #1 (label) then the
    // dim gap, with the roamed playhead notched in yellow.
    let (_, _, b) = sym(3, 1);
    assert_eq!(b, Color::Cyan, "clip cells:\n{}", grid(&buf));
    let (_, _, b) = sym(31, 1);
    assert_eq!(b, Color::DarkGray, "gap cells:\n{}", grid(&buf));
    let (s, f, _) = sym(9, 1);
    assert_eq!(
        (s.as_str(), f),
        ("▏", Color::Yellow),
        "roaming notch:\n{}",
        grid(&buf)
    );

    // Marker row: dim material extent under a yellow workable span
    // (the span [0, 9] covers it, so yellow wins); playhead notch
    // inside. The row rescales to fit the span past the timeline end.
    let (s, f, _) = sym(1, 2);
    assert_eq!(
        (s.as_str(), f),
        ("─", Color::Yellow),
        "workable span:\n{}",
        grid(&buf)
    );
    let (s, f, _) = sym(9, 2);
    assert_eq!(
        (s.as_str(), f),
        ("▏", Color::Yellow),
        "playhead:\n{}",
        grid(&buf)
    );
    let (s, f, _) = sym(58, 2);
    assert_eq!(
        (s.as_str(), f),
        ("─", Color::Yellow),
        "span reaches the far end:\n{}",
        grid(&buf)
    );
}

// While the crop-key editor is open, its keyframes join the marker row: the
// chapter diamond in magenta at each key's sequence time, from the same
// quantizer as the playhead. With the editor closed the same crop draws
// nothing.
#[test]
fn crop_keys_mode_marks_keyframes_on_the_marker_row() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut p = asset_project();
    let TimelineSegment::Clip(clip) = &mut p.timeline.tracks[0].segments[0] else {
        panic!("fixture clip");
    };
    clip.effects.push(Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![
            nle_core::timeline::CropKey::of(
                Seconds::from_integer(1),
                10.0,
                10.0,
                50.0,
                80.0,
                nle_core::timeline::Ease::Linear,
            ),
            nle_core::timeline::CropKey::of(
                Seconds::from_integer(2),
                20.0,
                20.0,
                60.0,
                60.0,
                nle_core::timeline::Ease::Linear,
            ),
        ],
        origin: Seconds::from_integer(0),
    });
    let mut app = App::new(p, temp_project_path("crop-key-row"));
    app.loaded = true;
    let fake = FakeMpv::new();

    let draw = |app: &App| {
        let mut term = Terminal::new(TestBackend::new(60, 8)).unwrap();
        term.draw(|f| {
            render_timeline(
                f,
                Rect {
                    x: 0,
                    y: 0,
                    width: 60,
                    height: 8,
                },
                app,
            )
        })
        .unwrap();
        term.backend().buffer().clone()
    };
    let diamonds = |buf: &ratatui::buffer::Buffer| -> Vec<(u16, u16, ratatui::style::Color)> {
        let mut found = Vec::new();
        for y in 0..8 {
            for x in 0..60 {
                if buf[(x, y)].symbol() == "◆" {
                    found.push((x, y, buf[(x, y)].fg));
                }
            }
        }
        found
    };

    // Closed: a keyed crop draws no keyframe glyphs.
    let buf = draw(&app);
    assert!(
        diamonds(&buf).is_empty(),
        "no keyframe glyphs while the editor is closed:\n{}",
        grid(&buf)
    );

    // Open the crop-key editor (x on the clip, Enter on the crop effect):
    // the two keys at 1 s and 2 s show as magenta diamonds.
    handle_key(&mut app, &fake, key('x'));
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    assert!(matches!(app.mode, Mode::EffectKeys(_)), "{:?}", app.mode);
    let buf = draw(&app);
    let found = diamonds(&buf);
    assert_eq!(found.len(), 2, "both keys marked:\n{}", grid(&buf));
    assert!(
        found.iter().all(|&(_, _, fg)| fg == Color::Magenta),
        "keyframe diamonds are magenta: {found:?}\n{}",
        grid(&buf)
    );

    // Same quantizer as the playhead: a key under the playhead shares its
    // column, and the playhead keeps the cell.
    app.playhead = 1.0;
    let buf = draw(&app);
    let total = app.total();
    let col = 1 + marker_col(1.0, total, 58);
    assert_eq!(
        buf[(col, 2)].symbol(),
        "▏",
        "the playhead wins the shared column:\n{}",
        grid(&buf)
    );
}
