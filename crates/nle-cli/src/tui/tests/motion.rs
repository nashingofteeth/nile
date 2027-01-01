use super::super::motion::{
    TimelineView, Viewport, cut_points, display_width, fmt_timecode, marker_col, next_clip_start,
    next_cut, next_gap_start, on_boundary, prev_clip_start, prev_cut, prev_gap_start, snap_to_cut,
    split_at_col, truncate_label,
};
use super::super::panels::timeline::{TRACK_GUTTER_W, render_timeline};
use super::super::view_state;
use nle_core::time::Seconds;

use super::super::keys::handle_key;
use super::*;
use ratatui::layout::Rect;
use ratatui::widgets::Block;

// Clip-edge dividers on the track row land on the same columns as the
// cut positions the marker row/playhead use (one quantizer).
#[test]
fn clip_edges_align_with_cut_positions() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    // Four equal clips on the shared asset → cuts at 3,6,9,12.
    let mut p = asset_project();
    p.timeline.video_track_mut().unwrap().segments = (1..=4)
        .map(|id| {
            TimelineSegment::Clip(Clip {
                id,
                asset: 1,
                asset_in: Seconds::from_integer(0),
                asset_out: Seconds::from_integer(3),
                speed: Seconds::from_integer(1),
                effects: Vec::new(),
                link: None,
            })
        })
        .collect();
    let app = App::new(p, temp_project_path("t"));
    let width = 80u16;
    let mut term = Terminal::new(TestBackend::new(width, 4)).unwrap();
    term.draw(|f| {
        render_timeline(
            f,
            Rect {
                x: 0,
                y: 0,
                width,
                height: 4,
            },
            &app,
        )
    })
    .unwrap();
    let buf = term.backend().buffer().clone();
    let inner = Block::bordered().inner(Rect {
        x: 0,
        y: 0,
        width,
        height: 4,
    });

    // Every drawn divider is a `▏` glyph at a clip boundary; collect
    // its column (buffer x, offset by the border) and compare to the
    // quantized cut.
    let divider_cols: Vec<u16> = (0..width)
        .filter(|&x| buf[(x, 1)].symbol() == "▏")
        .collect();
    for cut in [3.0, 6.0, 9.0] {
        let want = inner.x + marker_col(cut, 12.0, inner.width);
        assert!(
            divider_cols.contains(&want),
            "divider at cut {cut} → col {want}, got {divider_cols:?}"
        );
    }
}

#[test]
fn multi_track_timeline_width_matches_rendered_bar() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    let mut p = asset_project();
    p.timeline.add_track(TrackKind::Audio);
    p.timeline.add_track(TrackKind::Audio);
    p.timeline.video_track_mut().unwrap().segments = (1..=4)
        .map(|id| {
            TimelineSegment::Clip(Clip {
                id,
                asset: 1,
                asset_in: Seconds::from_integer(0),
                asset_out: Seconds::from_integer(3),
                speed: Seconds::from_integer(1),
                effects: Vec::new(),
                link: None,
            })
        })
        .collect();
    let mut app = App::new(p, temp_project_path("gutter-width"));
    app.note_terminal_width(60);
    let inner = Block::bordered().inner(Rect {
        x: 0,
        y: 0,
        width: 60,
        height: 12,
    });
    let rendered = inner.width - TRACK_GUTTER_W;
    assert_eq!(
        app.timeline_width, rendered,
        "the viewport starts from the rendered inner width and gutter"
    );

    let mut term = Terminal::new(TestBackend::new(60, 12)).unwrap();
    term.draw(|f| {
        render_timeline(
            f,
            Rect {
                x: 0,
                y: 0,
                width: 60,
                height: 12,
            },
            &app,
        )
    })
    .unwrap();
    let buf = term.backend().buffer().clone();
    let dividers: Vec<u16> = (0..60).filter(|&x| buf[(x, 1)].symbol() == "▏").collect();
    let view = app.timeline_viewport(app.timeline_width);
    for cut in [3.0, 6.0, 9.0] {
        let want = inner.x + TRACK_GUTTER_W + view.col(cut, app.timeline_width);
        assert!(
            dividers.contains(&want),
            "rendered cut {cut} at column {want}, got {dividers:?}"
        );
    }

    let mut single = App::new(asset_project(), temp_project_path("gutter-single"));
    single.note_terminal_width(60);
    assert_eq!(single.timeline_width, 58, "one track has no label gutter");
}

#[test]
fn fit_viewport_is_the_same_scale_as_marker_col() {
    for t in [0.0, 1.5, 7.0, 10.0] {
        assert_eq!(
            Viewport::fit(10.0).col(t, 40),
            marker_col(t, 10.0, 40),
            "fit must not drift from the shared quantizer"
        );
    }
}

#[test]
fn max_zoom_shows_one_frame_per_column() {
    let fps = Seconds::new(30, 1);
    let total = 10.0;
    let width = 40;
    let mut view = TimelineView::default();
    view.zoom_by(1e9, 5.0, total, width, Some(&fps));

    let span = view.viewport(total, width, Some(&fps)).span;
    assert!(
        (span - width as f64 / 30.0).abs() < 1e-9,
        "one frame per column, got {span}"
    );
}

#[test]
fn z_toggles_between_fit_and_one_frame_per_column() {
    let fps = Seconds::new(30, 1);
    let total = 10.0;
    let width = 40;
    let mut view = TimelineView::default();

    view.toggle(5.0, total, width, Some(&fps));
    let span = view.viewport(total, width, Some(&fps)).span;
    assert!((span - width as f64 / 30.0).abs() < 1e-9, "{span}");

    view.toggle(5.0, total, width, Some(&fps));
    assert_eq!(view, TimelineView::default(), "second z fits");
}

#[test]
fn zoom_out_stops_at_the_whole_timeline() {
    let fps = Seconds::new(30, 1);
    let mut view = TimelineView::default();
    for _ in 0..10 {
        view.zoom_by(0.5, 5.0, 10.0, 40, Some(&fps));
    }
    let viewport = view.viewport(10.0, 40, Some(&fps));
    assert_eq!(viewport.start, 0.0);
    assert_eq!(viewport.span, 10.0);
}

#[test]
fn zoom_keeps_the_playhead_on_its_column() {
    let fps = Seconds::new(30, 1);
    let mut view = TimelineView::default();
    view.zoom_by(2.0, 5.0, 10.0, 40, Some(&fps));
    let viewport = view.viewport(10.0, 40, Some(&fps));
    assert_eq!(
        viewport.col(5.0, 40),
        Viewport::fit(10.0).col(5.0, 40),
        "the zoom anchor stays put"
    );
}

#[test]
fn pan_and_follow_stay_inside_the_timeline() {
    let fps = Seconds::new(30, 1);
    let mut view = TimelineView::default();
    view.zoom_by(4.0, 0.0, 10.0, 40, Some(&fps));
    view.pan_by(-1.0, 10.0, 40, Some(&fps));
    assert_eq!(view.start, 0.0, "pan clamps at the start");

    view.pan_by(10.0, 10.0, 40, Some(&fps));
    let viewport = view.viewport(10.0, 40, Some(&fps));
    assert!(
        (view.start - (10.0 - viewport.span)).abs() < 1e-9,
        "pan clamps at the end"
    );

    view.follow(9.0, 10.0, 40, Some(&fps));
    let viewport = view.viewport(10.0, 40, Some(&fps));
    assert!(view.start <= 9.0 && 9.0 <= view.start + viewport.span);
}

#[test]
fn zoom_keys_pan_and_fit() {
    let path = temp_project_path("zoom-keys");
    let project = asset_project();
    project.save(&path).expect("seed project file");
    let mut app = App::new(project, path);
    app.loaded = true;
    app.note_terminal_width(40);
    let fake = FakeMpv::new();

    handle_key(&mut app, &fake, key('+'));
    let first = app.timeline_view.zoom;
    assert!(first > 1.0);
    assert_eq!(
        view_state::load(app.project.path()).view,
        app.timeline_view,
        "zoom saved"
    );
    handle_key(&mut app, &fake, key('='));
    assert!(app.timeline_view.zoom > first);

    let start = app.timeline_view.start;
    handle_key(
        &mut app,
        &fake,
        crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('f'),
            crossterm::event::KeyModifiers::CONTROL,
        ),
    );
    assert!(app.timeline_view.start > start, "Ctrl-f pans right");
    assert_eq!(
        view_state::load(app.project.path()).view,
        app.timeline_view,
        "pan saved"
    );

    handle_key(
        &mut app,
        &fake,
        crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('b'),
            crossterm::event::KeyModifiers::CONTROL,
        ),
    );
    assert!(app.timeline_view.start < 1.0, "Ctrl-b pans back");

    handle_key(&mut app, &fake, key('z'));
    assert!(
        app.timeline_view.zoom > first,
        "z jumps to the closest zoom, not fit"
    );
    assert_eq!(
        view_state::load(app.project.path()).view,
        app.timeline_view,
        "max zoom saved"
    );

    handle_key(&mut app, &fake, key('z'));
    assert_eq!(app.timeline_view, TimelineView::default());
    assert_eq!(
        view_state::load(app.project.path()).view,
        TimelineView::default(),
        "fit saved"
    );
}

#[test]
fn zooming_a_short_project_explains_the_cap() {
    let mut app = App::new(asset_project(), temp_project_path("zoom-short"));
    app.loaded = true;
    app.note_terminal_width(400); // wider than the whole 7 s project in frames
    let fake = FakeMpv::new();

    handle_key(&mut app, &fake, key('+'));
    assert_eq!(app.timeline_view, TimelineView::default());
    assert!(app.message.contains("shorter"), "{}", app.message);

    handle_key(&mut app, &fake, key('z'));
    assert_eq!(app.timeline_view, TimelineView::default());
    assert!(app.message.contains("shorter"), "{}", app.message);
}

#[test]
fn track_selection_is_saved_in_session_state() {
    let mut p = asset_project();
    p.timeline.add_track(TrackKind::Audio);
    let path = temp_project_path("track-state");
    p.save(&path).expect("seed project file");
    let mut app = App::new(p, path);
    app.loaded = true;
    app.note_terminal_width(40);
    let fake = FakeMpv::new();

    handle_key(&mut app, &fake, key('t'));
    assert_eq!(app.active_track, 1);
    assert_eq!(view_state::load(app.project.path()).active_track, 1);
}

#[test]
fn a_seek_keeps_the_playhead_in_view() {
    let mut app = App::new(asset_project(), temp_project_path("zoom-follow"));
    app.loaded = true;
    app.note_terminal_width(40);
    app.timeline_view.zoom = 4.0;
    app.seek_to(&FakeMpv::new(), 6.0);
    let view = app.timeline_viewport(app.timeline_width);
    assert!(
        view.start <= 6.0 && 6.0 <= view.start + view.span,
        "the playhead scrolled into view: {view:?}"
    );
}

// Extend mode has its own seek plumbing (`seek_to_mode`); it must follow the
// viewport too, or the playhead walks off-screen at zoom.
#[test]
fn an_extend_seek_keeps_the_playhead_in_view() {
    use nle_core::Armed;
    let mut app = App::new(asset_project(), temp_project_path("zoom-follow-extend"));
    app.loaded = true;
    app.note_terminal_width(40);
    app.timeline_view.zoom = 4.0;
    app.playhead = 3.0;
    app.mode = Mode::Extend(ExtendState {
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
    let fake = FakeMpv::new();
    for _ in 0..6 {
        handle_key(&mut app, &fake, key('l'));
    }
    let view = app.timeline_viewport(app.timeline_width);
    assert!(
        view.start <= app.playhead && app.playhead <= view.start + view.span,
        "extend seek followed the playhead: {view:?} playhead={}",
        app.playhead
    );
}

// The armed-track notch used to clamp to the edge column while the marker
// row hid an off-screen playhead. Both must agree: with the playhead outside
// the drawn span neither paints it.
#[test]
fn the_extend_notch_is_hidden_when_the_playhead_is_offscreen() {
    use nle_core::Armed;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut p = asset_project();
    // One unbroken clip: the row then carries no cut dividers (which also use
    // `▏`), so the glyph's absence is meaningful.
    p.timeline.video_track_mut().unwrap().segments = vec![seg_clip(1, 7)];
    let mut app = App::new(p, temp_project_path("notch-offscreen"));
    app.loaded = true;
    app.note_terminal_width(60);
    app.playhead = 3.0;
    app.mode = Mode::Extend(ExtendState {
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
    app.timeline_view.zoom = 8.0; // span ≈ 0.875 s
    app.timeline_view.start = 5.0; // window [5, 5.875), playhead at 3 s
    let mut term = Terminal::new(TestBackend::new(60, 4)).unwrap();
    term.draw(|f| {
        render_timeline(
            f,
            Rect {
                x: 0,
                y: 0,
                width: 60,
                height: 4,
            },
            &app,
        )
    })
    .unwrap();
    let buf = term.backend().buffer().clone();
    let rows: Vec<String> = (0..4)
        .map(|y| (0..60).map(|x| buf[(x, y)].symbol()).collect())
        .collect();
    assert!(
        rows.iter().all(|r| !r.contains('▏')),
        "no clamped notch or marker while the playhead is off-screen: {rows:?}"
    );
}

#[test]
fn timecode_formatting() {
    let fps30 = Seconds::new(30, 1);
    let fps60 = Seconds::new(60, 1);
    assert_eq!(fmt_timecode(0.0, Some(&fps30)), "00:00:00");
    assert_eq!(fmt_timecode(8.2, Some(&fps60)), "00:08:12");
    assert_eq!(fmt_timecode(62.25, Some(&fps30)), "01:02:08");
    assert_eq!(fmt_timecode(3661.0, Some(&fps30)), "1:01:01:00");
    assert_eq!(fmt_timecode(-5.0, Some(&fps30)), "00:00:00");
    assert_eq!(fmt_timecode(62.25, None), "01:02.2");
    assert_eq!(fmt_timecode(0.0, None), "00:00.0");
}

#[test]
fn cut_points_boundaries() {
    let pts = cut_points(&project(), 0);
    assert_eq!(pts, vec![0.0, 3.0, 5.0, 7.0]);
    let eps = 1e-6;
    assert_eq!(next_cut(&pts, 0.5, eps), Some(3.0));
    assert_eq!(next_cut(&pts, 3.0, eps), Some(5.0));
    assert_eq!(next_cut(&pts, 7.0, eps), None);
    assert_eq!(prev_cut(&pts, 4.0, eps), Some(3.0));
    assert_eq!(prev_cut(&pts, 0.0, eps), None);
    assert_eq!(next_cut(&pts, 2.9999999, 0.0167), Some(5.0));
}

#[test]
fn motions_tolerate_playhead_drift() {
    let pts = vec![0.0, 3.0, 5.0, 7.0];
    let eps = 0.5 / 30.0;
    assert_eq!(prev_cut(&pts, 3.0005, eps), Some(0.0));
    assert_eq!(prev_cut(&pts, 3.1, eps), Some(3.0));
    assert_eq!(prev_cut(&pts, 0.033, eps), Some(0.0));
    assert_eq!(next_cut(&pts, 2.9995, eps), Some(5.0));
    assert_eq!(next_clip_start(&project(), 2.9995, eps, 0), Some(5.0));
    assert_eq!(prev_clip_start(&project(), 3.0005, eps, 0), Some(0.0));
}

#[test]
fn gap_navigation_skips_clip_boundaries() {
    // project(): [C1 0..3][gap 3..5][C2 5..7]
    let eps = 0.5 / 30.0;
    assert_eq!(next_gap_start(&project(), 0.0, eps, 0), Some(3.0));
    assert_eq!(next_gap_start(&project(), 2.0, eps, 0), Some(3.0));
    // Within half a frame of the gap we're "at" it, so there is no next
    // one (same drift tolerance as `j`/`k`).
    assert_eq!(next_gap_start(&project(), 2.9995, eps, 0), None);
    assert_eq!(next_gap_start(&project(), 3.0, eps, 0), None);
    assert_eq!(next_gap_start(&project(), 6.0, eps, 0), None);
    assert_eq!(prev_gap_start(&project(), 7.0, eps, 0), Some(3.0));
    assert_eq!(prev_gap_start(&project(), 4.0, eps, 0), Some(3.0));
    assert_eq!(prev_gap_start(&project(), 2.0, eps, 0), None);
}

#[test]
fn n_and_shift_n_jump_to_gaps() {
    let mut app = App::new(project(), temp_project_path("t"));
    app.loaded = true;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('n'));
    assert_eq!(app.playhead, 3.0, "n → the gap start");
    // From the gap start there is no earlier gap; the playhead stays.
    handle_key(&mut app, &fake, key('N'));
    assert_eq!(app.playhead, 3.0);
    // From a clip past the gap, N comes back to it.
    app.playhead = 6.0;
    handle_key(&mut app, &fake, key('N'));
    assert_eq!(app.playhead, 3.0, "N → the previous gap start");
}

#[test]
fn on_boundary_detects_cuts_and_edges() {
    let p = project(); // cuts at 3 and 5; edges 0 and 7
    assert!(on_boundary(&p, 0.0, 0), "timeline start");
    assert!(on_boundary(&p, 3.0, 0));
    assert!(on_boundary(&p, 5.0, 0));
    assert!(on_boundary(&p, 7.0, 0), "timeline end");
    assert!(!on_boundary(&p, 1.5, 0));
    assert!(!on_boundary(&p, 4.0, 0));
}

#[test]
fn total_includes_the_sequence_tail() {
    // no tail concept in the segment model: total == sum of segments
    let app = App::new(project(), temp_project_path("t"));
    assert_eq!(app.total(), 7.0);
}

// Frame numbering is 0-based everywhere: timecode FF is 0-based.
#[test]
fn timecode_frames_are_zero_based() {
    let fps = Seconds::new(30, 1);
    assert_eq!(fmt_timecode(0.0, Some(&fps)), "00:00:00");
    assert_eq!(fmt_timecode(1.0, Some(&fps)), "00:01:00");
    assert_eq!(fmt_timecode(1.0 / 30.0, Some(&fps)), "00:00:01");
}

#[test]
fn snap_to_cut_is_magnetic_within_one_and_a_half_frames() {
    let mut p = project();
    p.fps = Some(Seconds::new(30, 1));
    let radius = 1.5 / 30.0;
    assert_eq!(snap_to_cut(3.0 + radius, &p, 0), 3.0);
    assert_eq!(snap_to_cut(3.0 - radius, &p, 0), 3.0);
    assert_eq!(snap_to_cut(3.5, &p, 0), 3.5);
    assert_eq!(snap_to_cut(1.0, &p, 0), 1.0);
}

#[test]
fn label_truncation_and_padding() {
    assert_eq!(truncate_label("red.mp4", 10), " red.mp4  ");
    assert_eq!(truncate_label("very-long-name.mp4", 8), "very-lon");
    assert_eq!(truncate_label("ab", 2), "ab");
    // Wide glyphs occupy two cells and are never cut in half.
    assert_eq!(truncate_label("日本", 6), " 日本 ");
    assert_eq!(truncate_label("日", 2), "日");
    assert_eq!(truncate_label("日本語", 5), "日本 ");
    assert_eq!(display_width("日本語"), 6);
}

#[test]
fn split_at_col_over_a_wide_glyph_preserves_cells() {
    // off inside the first and second cell of a two-cell glyph.
    assert_eq!(
        split_at_col("日本語", 2),
        ("日".to_string(), " 語".to_string())
    );
    assert_eq!(
        split_at_col("日本語", 3),
        ("日 ".to_string(), "語".to_string())
    );
    // Every offset keeps the exact cell counts on both sides of the marker.
    for off in 0..6 {
        let (before, after) = split_at_col("日本語", off);
        assert_eq!(display_width(&before), off, "before off={off}: {before:?}");
        assert_eq!(display_width(&after), 5 - off, "after off={off}: {after:?}");
    }
    // Row start and beyond-the-end offsets leave no phantom cells.
    assert_eq!(
        split_at_col("日本語", 0),
        (String::new(), " 本語".to_string())
    );
    assert_eq!(
        split_at_col("日本語", 6),
        ("日本語".to_string(), String::new())
    );
    assert_eq!(
        split_at_col("日本語", 9),
        ("日本語".to_string(), String::new())
    );
}
