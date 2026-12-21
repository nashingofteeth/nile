use super::*;

// `X` opens the panel on the clip under the playhead; a gap or an audio
// clip is refused with a message instead of an empty panel.
#[test]
fn x_opens_the_effects_panel_on_the_clip_under_the_playhead() {
    let fake = FakeMpv::new();
    let mut app = App::new(asset_project(), temp_project_path("fx-open"));
    app.loaded = true;
    app.playhead = 1.0;
    handle_key(&mut app, &fake, key('x'));
    assert!(is_fx(&app));
    assert_eq!(
        fx_state(&app),
        Some(&FxState {
            clip: 1,
            sel: 0,
            form: None
        }),
        "clip #1 is under the playhead"
    );
    assert_eq!(app.message, "effects");

    let mut app = App::new(asset_project(), temp_project_path("fx-gap"));
    app.loaded = true;
    app.playhead = 4.0; // the gap between the clips
    handle_key(&mut app, &fake, key('x'));
    assert!(!is_fx(&app));
    assert!(app.message.contains("onto a clip"), "{}", app.message);

    let mut p = asset_project();
    let ai = p.timeline.add_track(TrackKind::Audio);
    p.timeline.tracks[ai].segments = vec![TimelineSegment::Clip(nle_core::Clip::new(
        9,
        1,
        Seconds::from_integer(0),
        Seconds::from_integer(2),
    ))];
    let mut app = App::new(p, temp_project_path("fx-audio"));
    app.loaded = true;
    app.active_track = ai;
    app.playhead = 0.5;
    handle_key(&mut app, &fake, key('x'));
    assert!(!is_fx(&app));
    assert!(app.message.contains("video clips"), "{}", app.message);
}

// The form shows the current length beside the blank input.
#[test]
fn the_transition_form_renders_current_frames() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut app = App::new(asset_project(), temp_project_path("t"));
    app.mode = Mode::Transition(TransitionForm {
        id: 4,
        start: 2.0,
        kind: TransitionKind::Dissolve,
        current_kind: TransitionKind::Dissolve,
        color: "white".into(),
        frames: "15".into(),
        rate: String::new(),
        current: 30,
        focus: TransitionFocus::Frames,
    });
    let mut term = Terminal::new(TestBackend::new(60, 8)).unwrap();
    term.draw(|f| render_transition_form(f, f.area(), &app))
        .unwrap();
    let buf = term.backend().buffer().clone();
    let text: String = (0..8u16)
        .map(|y| (0..60u16).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("transition #4"), "{text}");
    assert!(text.contains("type") && text.contains("dissolve"), "{text}");
    assert!(text.contains("color") && text.contains("—"), "{text}");
    assert!(text.contains("frames"), "{text}");
    assert!(text.contains("15") && text.contains("was 30"), "{text}");
    assert!(
        text.contains("rate %") && text.contains("was 100"),
        "{text}"
    );
}

#[test]
fn the_transition_form_renders_dip_color_and_focused_row() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut app = App::new(asset_project(), temp_project_path("t"));
    let kind = TransitionKind::Dip {
        color: nle_core::timeline::Rgb {
            r: 0x12,
            g: 0xab,
            b: 0xff,
        },
    };
    app.mode = Mode::Transition(TransitionForm {
        id: 7,
        start: 2.0,
        kind,
        current_kind: kind,
        color: "#12abff".into(),
        frames: String::new(),
        rate: "50".into(),
        current: 30,
        focus: TransitionFocus::Color,
    });
    let mut term = Terminal::new(TestBackend::new(80, 8)).unwrap();
    term.draw(|f| render_transition_form(f, f.area(), &app))
        .unwrap();
    let buf = term.backend().buffer().clone();
    let text: String = (0..8u16)
        .map(|y| (0..80u16).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("transition #7"), "{text}");
    assert!(text.contains("dip"), "{text}");
    assert!(
        text.contains("#12abff▏"),
        "focused color shows cursor: {text}"
    );
    assert!(text.contains("rate %") && text.contains("50"), "{text}");
}

/// The crop form renders its fields and its only key hints inside the info
/// area, which has no scroll: on 80x18 the old min-info floor clipped
/// `height` and the hint lines.
#[test]
fn crop_form_keeps_its_fields_and_hints_at_80x18() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let fake = FakeMpv::new();
    let mut app = App::new(asset_project(), temp_project_path("fx-crop-80x18"));
    app.loaded = true;
    app.playhead = 1.0;
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, key('c'));
    assert!(
        fx_state(&app).is_some_and(|st| st.form.is_some()),
        "the crop form is open: {:?}",
        app.message
    );
    let mut term = Terminal::new(TestBackend::new(80, 18)).unwrap();
    term.draw(|f| render(f, &app)).unwrap();
    let buf = term.backend().buffer().clone();
    let text: String = (0..18u16)
        .map(|y| (0..80u16).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        text.contains("height"),
        "the fourth field is visible:\n{text}"
    );
    for hint in hints_for(&app) {
        assert!(
            text.contains(hint.trim()),
            "hint {hint:?} is clipped at 80x18:\n{text}"
        );
    }
}

// The info floor must count wrapped hint rows, and it must outrank the
// timeline's four-row minimum: 70x20 wraps the crop hint, 80x15 has only 15
// rows for one track + the form.
#[test]
fn crop_form_keeps_its_hints_on_narrow_and_short_terminals() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    for (width, height, tracks) in [(70u16, 20u16, 3usize), (80, 15, 1)] {
        let fake = FakeMpv::new();
        let mut p = asset_project();
        while p.timeline.tracks.len() < tracks {
            p.timeline.add_track(nle_core::timeline::TrackKind::Video);
        }
        let mut app = App::new(p, temp_project_path(&format!("fx-crop-{width}x{height}")));
        app.loaded = true;
        app.playhead = 1.0;
        handle_key(&mut app, &fake, key('x'));
        handle_key(&mut app, &fake, key('c'));
        let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
        term.draw(|f| render(f, &app)).unwrap();
        let buf = term.backend().buffer().clone();
        let text: String = (0..height)
            .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            text.contains("height"),
            "{width}x{height}: the fourth field is clipped:\n{text}"
        );
        assert!(
            text.contains("ctrl-u clears"),
            "{width}x{height}: the last hint is clipped:\n{text}"
        );
    }
}

// Policy: the open form's fields outrank the timeline and its hints. At 40×8
// the four fields must survive even though the timeline and form hints cannot.
#[test]
fn crop_form_keeps_its_fields_at_40x8() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let fake = FakeMpv::new();
    let mut app = App::new(asset_project(), temp_project_path("fx-crop-40x8"));
    app.loaded = true;
    app.playhead = 1.0;
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, key('c'));
    let mut term = Terminal::new(TestBackend::new(40, 8)).unwrap();
    term.draw(|f| render(f, &app)).unwrap();
    let buf = term.backend().buffer().clone();
    let text: String = (0..8u16)
        .map(|y| (0..40u16).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n");
    for field in ["x %", "y %", "width %", "height %"] {
        assert!(
            text.contains(field),
            "40x8: field {field:?} is clipped:\n{text}"
        );
    }
    assert!(
        !text.contains("ctrl-u clears"),
        "40x8: the form hints drop before a field:\n{text}"
    );
    assert_eq!(
        crate::tui::panels::panel_heights_with_info(1, 0, 0, 40, 8, &hints_for(&app), 6),
        (1, 0, 0),
        "status 1 + timeline 1 + form 6 exactly fills 40x8"
    );
}
