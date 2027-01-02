use super::*;

// A blend's boundary is a bare colour change (no bar), while a hard
// boundary keeps the left-aligned `▏` that lines up with the marker — a
// dotted box glyph would read as permeable but sits mid-cell.
#[test]
fn a_blend_boundary_has_no_bar() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut app = App::new(asset_project(), temp_project_path("t"));
    let batch = edit::add_transition_on(
        &app.project,
        0,
        3.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    app.project.apply(batch, 0).unwrap();
    app.playhead = 5.0; // the gap|clip cut, after the blend
    let mut term = Terminal::new(TestBackend::new(60, 6)).unwrap();
    term.draw(|f| {
        render_timeline(
            f,
            Rect {
                x: 0,
                y: 0,
                width: 60,
                height: 6,
            },
            &app,
        )
    })
    .unwrap();
    let buf = term.backend().buffer();
    let row = |y: u16| -> String {
        (0..60)
            .map(|x| buf[(x, y)].symbol().chars().next().unwrap_or(' '))
            .collect()
    };
    let (track, marker) = (row(1), row(2));
    assert!(!track.contains('┆'), "no dotted divider:\n{}", grid(buf));
    let hard = track
        .find('▏')
        .unwrap_or_else(|| panic!("a hard divider after the gap:\n{}", grid(buf)));
    let mark = marker
        .find('▏')
        .unwrap_or_else(|| panic!("the playhead marker:\n{}", grid(buf)));
    assert_eq!(
        hard,
        mark,
        "the hard divider aligns with the marker:\n{}",
        grid(buf)
    );
}

// Chapter markers draw their own glyph at their start, through the same
// quantizer as the playhead and verdicts: they are hidden off-viewport like a
// check, they outrank a passing verdict on a shared column, and a failure
// still wins.
#[test]
fn chapter_markers_mark_the_marker_row() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut p = asset_project();
    let anchor = |source: i64| nle_core::Anchor::Timeline {
        start: nle_core::ClipPoint {
            clip: 1,
            source: Seconds::from_integer(source),
        },
        end: nle_core::ClipPoint {
            clip: 1,
            source: Seconds::from_integer(source),
        },
    };
    let provenance = || nle_core::Provenance {
        actor: nle_core::Actor::Human,
        at: 0,
    };
    // Clip #1 starts at timeline 0 with asset_in 1, so source 2 is t 1.
    p.add_annotation(
        1,
        nle_core::AnnotationKind::Marker {
            text: Some("Intro".into()),
        },
        anchor(2),
        provenance(),
    )
    .unwrap();
    let check = p
        .add_annotation(
            1,
            nle_core::AnnotationKind::Expectation {
                expect: nle_core::Expectation::Cam {
                    asset: Some(1),
                    group: None,
                    tolerance_frames: 0,
                },
            },
            anchor(2),
            provenance(),
        )
        .unwrap();
    let mut app = App::new(p, temp_project_path("marker-row"));
    app.playhead = 4.0; // the gap, off the marker's column
    app.checks.entry(1).or_default().insert(
        check,
        CheckMark {
            result: CheckResult::Pass,
            start: 1.0,
        },
    );

    let draw = |app: &App| {
        let mut term = Terminal::new(TestBackend::new(60, 6)).unwrap();
        term.draw(|f| {
            render_timeline(
                f,
                Rect {
                    x: 0,
                    y: 0,
                    width: 60,
                    height: 6,
                },
                app,
            )
        })
        .unwrap();
        term.backend().buffer().clone()
    };
    let cell = |buf: &ratatui::buffer::Buffer, total: f64, t: f64| {
        let (x, y) = (1 + marker_col(t, total, 58), 2);
        (buf[(x, y)].symbol().to_string(), buf[(x, y)].fg)
    };
    let buf = draw(&app);
    let total = app.total();
    assert_eq!(
        cell(&buf, total, 1.0),
        ("◆".to_string(), Color::Cyan),
        "a marker beats a passing check:\n{}",
        grid(&buf)
    );
    assert_eq!(
        cell(&buf, total, 0.0).0,
        " ",
        "the marker's column is the only one:\n{}",
        grid(&buf)
    );

    // An unverifiable check is a real verdict too, and outranks the marker.
    app.checks.entry(1).or_default().insert(
        check,
        CheckMark {
            result: CheckResult::Unverifiable,
            start: 1.0,
        },
    );
    let buf = draw(&app);
    assert_eq!(
        cell(&buf, total, 1.0),
        ("?".to_string(), Color::Yellow),
        "unverifiable > marker:\n{}",
        grid(&buf)
    );

    // A failure is a real verdict and wins the shared column.
    app.checks.entry(1).or_default().insert(
        check,
        CheckMark {
            result: CheckResult::Fail,
            start: 1.0,
        },
    );
    let buf = draw(&app);
    assert_eq!(
        cell(&buf, total, 1.0),
        ("✗".to_string(), Color::Red),
        "fail > marker:\n{}",
        grid(&buf)
    );

    // Scrolled past it: an off-viewport start hides like the playhead.
    app.timeline_view.zoom = 4.0;
    app.timeline_view.start = 5.0; // visible 5.0..6.93
    let buf = draw(&app);
    let row: String = (0..60)
        .map(|x| buf[(x, 2)].symbol().chars().next().unwrap_or(' '))
        .collect();
    assert!(
        !row.contains('◆'),
        "the marker is off-screen:\n{}",
        grid(&buf)
    );
}
// `:annotation check` verdicts share the marker row with the playhead: each
// sits at its anchor's start, from the same quantizer, only for an annotation
// on the active sequence, and the most severe verdict wins a shared column.
#[test]
fn check_verdicts_mark_the_marker_row() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut p = asset_project();
    let second = p
        .add_sequence("Second", Some(Seconds::new(30, 1)), None)
        .unwrap();
    // Sequence 2 needs material for an expectation's anchor to resolve; it is
    // only used to prove the row reads the *active* sequence's map.
    p.sequence_mut(second).unwrap().timeline.tracks = vec![Track {
        kind: TrackKind::Video,
        muted: false,
        sync: true,
        segments: vec![seg_clip(1, 2)],
    }];
    let anchor = |clip: u32, from: i64, to: i64| nle_core::Anchor::Timeline {
        start: nle_core::ClipPoint {
            clip,
            source: Seconds::from_integer(from),
        },
        end: nle_core::ClipPoint {
            clip,
            source: Seconds::from_integer(to),
        },
    };
    let provenance = || nle_core::Provenance {
        actor: nle_core::Actor::Human,
        at: 0,
    };
    let expect = || nle_core::AnnotationKind::Expectation {
        expect: nle_core::Expectation::Cam {
            asset: Some(1),
            group: None,
            tolerance_frames: 0,
        },
    };
    let mut add = |sequence: u32, span: (u32, i64, i64)| {
        p.add_annotation(
            sequence,
            expect(),
            anchor(span.0, span.1, span.2),
            provenance(),
        )
        .unwrap()
    };
    // Timeline seconds 0 and 5 (clip #2 starts at 5); 1 and 2 carry a pair of
    // verdicts each to pin the precedence rule.
    let pass = add(1, (1, 1, 2)); // t 0
    let hazel = add(1, (1, 2, 3)); // t 1
    let same_fail = add(1, (1, 2, 3)); // t 1, same column as hazel
    let same_pass = add(1, (1, 3, 3)); // t 2 (a point)
    let same_hazel = add(1, (1, 3, 3)); // t 2, same column as same_pass
    let fail = add(1, (2, 0, 2)); // t 5
    // Same expectation, another sequence: stored in its own map, never drawn
    // on sequence #1.
    let elsewhere = add(second, (1, 1, 2));

    let mut app = App::new(p, temp_project_path("check-row"));
    app.playhead = 4.0; // the gap, off every verdict column
    let mark = |result, start| CheckMark { result, start };
    app.checks.entry(1).or_default().extend([
        (pass, mark(CheckResult::Pass, 0.0)),
        (hazel, mark(CheckResult::Unverifiable, 1.0)),
        (same_fail, mark(CheckResult::Fail, 1.0)),
        (same_pass, mark(CheckResult::Pass, 2.0)),
        (same_hazel, mark(CheckResult::Unverifiable, 2.0)),
        (fail, mark(CheckResult::Fail, 5.0)),
        // A stale id can satisfy the map without naming an annotation here.
        (99, mark(CheckResult::Pass, 3.0)),
    ]);
    app.checks
        .entry(second)
        .or_default()
        .insert(elsewhere, mark(CheckResult::Pass, 1.5));

    let draw = |app: &App| {
        let mut term = Terminal::new(TestBackend::new(60, 6)).unwrap();
        term.draw(|f| {
            render_timeline(
                f,
                Rect {
                    x: 0,
                    y: 0,
                    width: 60,
                    height: 6,
                },
                app,
            )
        })
        .unwrap();
        term.backend().buffer().clone()
    };
    // One track means no label gutter: the bar starts after the border and
    // the marker row is the second inner row. Columns come from the
    // playhead's own quantizer, so a drift between them fails the test.
    let x = |total: f64, t: f64| 1 + marker_col(t, total, 58);
    let cell = |buf: &ratatui::buffer::Buffer, total: f64, t: f64| {
        let (x, y) = (x(total, t), 2);
        (buf[(x, y)].symbol().to_string(), buf[(x, y)].fg)
    };
    let buf = draw(&app);
    let total = app.total();
    assert_eq!(
        cell(&buf, total, 0.0),
        ("✓".to_string(), Color::Green),
        "verdict at 0:\n{}",
        grid(&buf)
    );
    // Fail > Unverifiable and Unverifiable > Pass on one column.
    assert_eq!(
        cell(&buf, total, 1.0),
        ("✗".to_string(), Color::Red),
        "verdict at 1:\n{}",
        grid(&buf)
    );
    assert_eq!(
        cell(&buf, total, 2.0),
        ("?".to_string(), Color::Yellow),
        "verdict at 2:\n{}",
        grid(&buf)
    );
    assert_eq!(
        cell(&buf, total, 5.0),
        ("✗".to_string(), Color::Red),
        "verdict at 5:\n{}",
        grid(&buf)
    );
    assert_eq!(
        cell(&buf, total, 3.0).0,
        " ",
        "stale id: no annotation, no glyph:\n{}",
        grid(&buf)
    );
    assert_eq!(
        cell(&buf, total, 1.5).0,
        " ",
        "another sequence's verdict does not mark this one:\n{}",
        grid(&buf)
    );

    // Scrolled past them: an off-viewport start hides like the playhead
    // instead of piling on the left edge.
    app.timeline_view.zoom = 4.0;
    app.timeline_view.start = 5.0; // visible 5.0..6.93
    let buf = draw(&app);
    let row: String = (0..60)
        .map(|x| buf[(x, 2)].symbol().chars().next().unwrap_or(' '))
        .collect();
    assert_eq!(
        row.matches('✗').count(),
        1,
        "the visible verdict:\n{}",
        grid(&buf)
    );
    assert!(
        !row.contains(['✓', '?']),
        "the rest are off-screen:\n{}",
        grid(&buf)
    );

    // Switch to sequence #2: its own map marks its own timeline.
    app.project.select_sequence(second).unwrap();
    app.playhead = 0.0;
    app.timeline_view.zoom = 1.0;
    app.timeline_view.start = 0.0; // fit its 2 s timeline
    let buf = draw(&app);
    let total = app.total();
    assert_eq!(
        cell(&buf, total, 1.5),
        ("✓".to_string(), Color::Green),
        "sequence #2 verdict:\n{}",
        grid(&buf)
    );
    let row: String = (0..60)
        .map(|x| buf[(x, 2)].symbol().chars().next().unwrap_or(' '))
        .collect();
    assert_eq!(
        row.matches('✓').count(),
        1,
        "only sequence #2's verdict shows:\n{}",
        grid(&buf)
    );
    assert!(
        !row.contains(['✗', '?']),
        "no stale verdicts:\n{}",
        grid(&buf)
    );
}

#[test]
fn multi_track_timeline_draws_a_row_per_track() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut p = asset_project();
    p.timeline.add_track(TrackKind::Audio); // index 1, empty
    let mut app = App::new(p, temp_project_path("t"));
    app.active_track = 1;
    let mut term = Terminal::new(TestBackend::new(60, 6)).unwrap();
    term.draw(|f| {
        render_timeline(
            f,
            Rect {
                x: 0,
                y: 0,
                width: 60,
                height: 6,
            },
            &app,
        )
    })
    .unwrap();
    let buf = term.backend().buffer().clone();
    let row = |y: u16| {
        (0..60)
            .map(|x| buf[(x, y)].symbol().to_string())
            .collect::<String>()
    };
    // With two tracks the gutter appears: row 1 is v1, row 2 is a1.
    assert!(row(1).contains("v1"), "v1 row:\n{}", grid(&buf));
    assert!(row(2).contains("a1"), "a1 row:\n{}", grid(&buf));
    assert!(!row(1).contains("a1"), "only v1 on row 1:\n{}", grid(&buf));
}

// Sync off is an opt-out from the base track's ripple. Mark it in the
// track gutter whether or not the track is active; the synced and opted-out
// labels keep the same bar origin, and toggle/undo/redo refresh the marker
// through the normal render path.
#[test]
fn sync_off_tracks_are_marked_in_the_timeline_gutter() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut p = asset_project();
    let overlay = p.timeline.add_track(TrackKind::Video); // v2, sync on
    let mut app = App::new(p, temp_project_path("sync-gutter"));
    app.active_track = overlay;

    let draw = |app: &App| {
        let mut term = Terminal::new(TestBackend::new(60, 6)).unwrap();
        term.draw(|f| {
            render_timeline(
                f,
                Rect {
                    x: 0,
                    y: 0,
                    width: 60,
                    height: 6,
                },
                app,
            )
        })
        .unwrap();
        term.backend().buffer().clone()
    };
    let row = |buf: &ratatui::buffer::Buffer, y: u16| {
        (0..60)
            .map(|x| buf[(x, y)].symbol().to_string())
            .collect::<String>()
    };

    let buf = draw(&app);
    assert!(
        row(&buf, 1).contains(" v1  "),
        "synced v1 gutter:\n{}",
        grid(&buf)
    );
    assert!(
        row(&buf, 2).contains(" v2  "),
        "synced v2 gutter:\n{}",
        grid(&buf)
    );

    cmd(&mut app, "track sync 2 off");
    assert!(app.message.contains("sync off"), "{}", app.message);
    let buf = draw(&app);
    let off_row = row(&buf, 2);
    assert!(
        off_row.starts_with("│ v2- "),
        "sync-off gutter:\n{}",
        grid(&buf)
    );
    assert!(
        row(&buf, 1).starts_with("│ v1  "),
        "v1 stays synced:\n{}",
        grid(&buf)
    );
    assert_eq!(
        buf[(4, 2)].symbol(),
        "-",
        "the marker sits in the gutter, before the bar:\n{}",
        grid(&buf)
    );
    assert_eq!(
        buf[(4, 2)].fg,
        Color::Yellow,
        "the marker is yellow:\n{}",
        grid(&buf)
    );

    // The marker belongs to the track, not only to the active row.
    app.active_track = 0;
    let buf = draw(&app);
    assert!(
        row(&buf, 2).starts_with("│ v2- "),
        "inactive track keeps the marker:\n{}",
        grid(&buf)
    );
    assert_eq!(
        buf[(4, 2)].fg,
        Color::Yellow,
        "inactive marker is yellow:\n{}",
        grid(&buf)
    );

    cmd(&mut app, "undo");
    assert!(app.project.timeline.track(overlay).unwrap().sync);
    let buf = draw(&app);
    assert!(
        row(&buf, 2).contains(" v2  "),
        "undo restores sync:\n{}",
        grid(&buf)
    );
    assert!(
        !row(&buf, 2).contains(" v2- "),
        "undo clears the marker:\n{}",
        grid(&buf)
    );

    cmd(&mut app, "redo");
    assert!(!app.project.timeline.track(overlay).unwrap().sync);
    let buf = draw(&app);
    assert!(
        row(&buf, 2).contains(" v2- "),
        "redo restores sync off:\n{}",
        grid(&buf)
    );

    cmd(&mut app, "track sync 2 on");
    let buf = draw(&app);
    assert!(
        row(&buf, 2).contains(" v2  "),
        "sync on clears the marker:\n{}",
        grid(&buf)
    );
    assert!(
        !row(&buf, 2).contains(" v2- "),
        "sync off marker gone:\n{}",
        grid(&buf)
    );
}

// A blend's dividers are permeable — the transition is part of both
// neighbours — so the clip reads as reaching into it.
#[test]
fn a_blend_boundary_is_permeable() {
    let mut app = App::new(asset_project(), temp_project_path("blend-divider"));
    let batch = edit::add_transition_on(
        &app.project,
        0,
        3.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    app.project.apply(batch, 0).unwrap();
    // [C1 0..2][blend 2..3)[gap 3..5)[C2 5..7)
    let parts = track_parts(&app.project, &app.project.timeline.tracks[0], 7.0);
    assert_eq!(parts.len(), 4, "{parts:?}");
    assert!(!parts[0].3, "the first part has no left divider");
    assert!(parts[1].3, "the blend's left divider is permeable");
    assert!(parts[2].3, "the part after a blend is permeable too");
    assert!(!parts[3].3, "the gap separates C2 from the blend");
}

// A track shorter than the timeline reads as a trailing gap, not blank.
#[test]
fn shorter_track_pads_with_a_trailing_gap() {
    let mut p = asset_project(); // track 0 ends at 7.0
    let a = p.media[0].id;
    let ti = p.timeline.add_track(TrackKind::Video);
    p.timeline.tracks[ti].segments = vec![TimelineSegment::Clip(nle_core::Clip {
        id: 7,
        asset: a,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(2),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })];
    // The 2 s track is padded to the 7 s timeline with a 5 s gap.
    let parts = track_parts(&p, &p.timeline.tracks[ti], 7.0);
    assert_eq!(parts.len(), 2, "{parts:?}");
    let (dur, label, _, _) = parts.last().unwrap();
    assert_eq!(label, "gap");
    assert!((dur - 5.0).abs() < 1e-9, "{dur}");
    // A track that already reaches the end gains nothing.
    assert_eq!(track_parts(&p, &p.timeline.tracks[0], 7.0).len(), 3);
}

// A clip with effects is marked in the row; the prefix survives a narrow
// cell, where a suffix would be truncated away.
#[test]
fn a_clip_with_effects_is_marked_in_the_track_row() {
    let mut p = asset_project();
    if let TimelineSegment::Clip(c) = &mut p.timeline.tracks[0].segments[0] {
        c.effects = vec![nle_core::timeline::Effect::eq(0.0, 1.0, 1.0)];
    }
    let parts = track_parts(&p, &p.timeline.tracks[0], 7.0);
    assert_eq!(parts[0].1, "*red.mp4", "{parts:?}");
    assert_eq!(parts[1].1, "gap", "only the clip is marked");
}

// A zoomed viewport draws only the visible time window.
#[test]
fn a_zoomed_timeline_draws_only_the_visible_window() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut p = asset_project();
    let (blue, _) = p
        .add_asset("/media/blue.mp4".into(), p.asset(1).unwrap().probe.clone())
        .expect("asset");
    if let TimelineSegment::Clip(c) = &mut p.timeline.tracks[0].segments[2] {
        c.asset = blue;
    }
    let mut app = App::new(p, temp_project_path("zoom-render"));
    app.loaded = true;
    app.playhead = 5.5;
    app.timeline_view.zoom = 4.0;
    app.timeline_view.start = 5.0; // visible 5.0..6.75 of the 7 s timeline

    let mut term = Terminal::new(TestBackend::new(40, 6)).unwrap();
    term.draw(|f| {
        render_timeline(
            f,
            Rect {
                x: 0,
                y: 0,
                width: 40,
                height: 6,
            },
            &app,
        )
    })
    .unwrap();
    let buf = term.backend().buffer();
    let text: String = (0..6)
        .flat_map(|y| (0..40).map(move |x| buf[(x, y)].symbol().chars().next().unwrap_or(' ')))
        .collect();
    assert!(
        text.contains("blue.mp4"),
        "the visible clip is drawn:\n{}",
        grid(buf)
    );
    assert!(
        !text.contains("red.mp4"),
        "the off-screen first clip is not drawn:\n{}",
        grid(buf)
    );
}

// The full render shows every track's gutter on a normal terminal.
#[test]
fn all_tracks_are_visible_in_the_timeline_panel() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut p = asset_project();
    p.timeline.add_track(TrackKind::Video); // v2
    p.timeline.add_track(TrackKind::Audio); // a1
    let app = App::new(p, temp_project_path("t"));
    let mut term = Terminal::new(TestBackend::new(60, 24)).unwrap();
    term.draw(|f| render(f, &app)).unwrap();
    let buf = term.backend().buffer().clone();
    let row = |y: u16| {
        (0..60)
            .map(|x| buf[(x, y)].symbol().to_string())
            .collect::<String>()
    };
    // status at y=0, timeline border at y=1, tracks at y=2.., marker last.
    assert!(row(2).contains("v1"), "v1 row:\n{}", grid(&buf));
    assert!(row(3).contains("v2"), "v2 row:\n{}", grid(&buf));
    assert!(row(4).contains("a1"), "a1 row:\n{}", grid(&buf));
}

// A wide-character label must still fill its exact cell range: truncation
// and padding use display width, so dividers stay on the quantizer's cut
// columns and mouse hit testing selects the same drawn segment.
#[test]
fn wide_text_labels_keep_cut_dividers_on_marker_col() {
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
    let mut app = App::new(p, temp_project_path("wide-label"));
    app.playhead = 4.0; // the cut into clip #3
    let width = 60u16;
    let rect = Rect {
        x: 0,
        y: 0,
        width,
        height: 4,
    };
    let mut term = Terminal::new(TestBackend::new(width, 4)).unwrap();
    term.draw(|f| render_timeline(f, rect, &app)).unwrap();
    let buf = term.backend().buffer().clone();
    let inner = Block::bordered().inner(rect);
    let total = app.total();
    let cut_col = |cut: f64| inner.x + marker_col(cut, total, inner.width);
    let divider_cols: Vec<u16> = (0..width)
        .filter(|&x| buf[(x, 1)].symbol() == "▏")
        .collect();
    let mut want = vec![cut_col(2.0), cut_col(4.0)];
    want.sort_unstable();
    assert_eq!(
        divider_cols,
        want,
        "hard dividers stay on their cut columns:\n{}",
        grid(&buf)
    );
    let marker_cols: Vec<u16> = (0..width)
        .filter(|&x| buf[(x, 2)].symbol() == "▏")
        .collect();
    assert_eq!(
        marker_cols,
        vec![cut_col(4.0)],
        "the marker row sits on the cut:\n{}",
        grid(&buf)
    );

    // The drawn edge of clip #3 is also its click target.
    let area = Rect::new(0, 0, 80, 24);
    app.note_terminal_width(area.width);
    let timeline = crate::tui::panels::frame_areas(area, &app).timeline;
    let bar = Block::bordered().inner(timeline);
    let view = app.timeline_viewport(bar.width);
    let click_x = bar.x + view.col(4.0, bar.width);
    let click = |kind| crossterm::event::MouseEvent {
        kind,
        column: click_x,
        row: bar.y,
        modifiers: crossterm::event::KeyModifiers::NONE,
    };
    use crate::tui::keys::mouse::handle_mouse;
    use crossterm::event::{MouseButton, MouseEventKind};
    assert!(
        handle_mouse(
            &mut app,
            click(MouseEventKind::Down(MouseButton::Left)),
            area
        ),
        "the drawn cut cell is selectable:\n{}",
        grid(&buf)
    );
    assert!(
        handle_mouse(&mut app, click(MouseEventKind::Up(MouseButton::Left)), area),
        "the release ends the click:\n{}",
        grid(&buf)
    );
    assert_eq!(
        crate::tui::keys::visual::selection(&app),
        Some((0, 2, 2)),
        "clicking the drawn clip #3 edge selects segment #3:\n{}",
        grid(&buf)
    );
}

// A nested segment draws its blue band with the segment id `nile show` and
// report provenance use, so TUI and textual summaries cannot drift.
#[test]
fn a_nested_segment_band_names_the_same_segment_as_show() {
    use nle_core::timeline::{NestedSequence, Segment};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut project = asset_project();
    let fps = project.fps;
    let video = project.video.clone();
    let child = project.add_sequence("Child", fps, video).unwrap();
    project.timeline.tracks[0].segments = vec![Segment::Sequence(NestedSequence::new(
        5,
        child,
        Seconds::from_integer(0),
        Seconds::from_integer(2),
    ))];
    let app = App::new(project, temp_project_path("nested-band"));
    let mut term = Terminal::new(TestBackend::new(60, 6)).unwrap();
    term.draw(|f| {
        render_timeline(
            f,
            Rect {
                x: 0,
                y: 0,
                width: 60,
                height: 6,
            },
            &app,
        )
    })
    .unwrap();
    let text = grid(term.backend().buffer());
    assert!(
        text.contains("nested #5"),
        "blue band names the nested segment:\n{text}"
    );
    let shown = crate::cmd::project::show_report(&app.project);
    assert!(
        shown.contains("nested sequence #5") && shown.contains(&format!("(seq #{child} 0–2)")),
        "show names the same nested segment/window:\n{shown}"
    );
}
