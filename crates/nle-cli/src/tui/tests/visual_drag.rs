//! Mouse drag selection in Visual (select) mode: the drag resolves the same
//! inclusive segment range as the key motions, and the render highlights both
//! ends through the shared `Viewport::col` quantizer.

use super::super::keys::handle_key;
use super::super::keys::mouse::handle_mouse;
use super::super::panels::timeline::{TRACK_GUTTER_W, hit_test};
use super::super::panels::{frame_areas, render};
use super::*;
use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::style::Color;
use ratatui::widgets::Block;

const AREA_W: u16 = 80;
const AREA_H: u16 = 24;

fn four_clip_app(tag: &str) -> App {
    let mut p = asset_project();
    // Four equal clips: 0..3, 3..6, 6..9, 9..12 on track 0.
    p.timeline.video_track_mut().unwrap().segments = (1..=4).map(|id| seg_clip(id, 3)).collect();
    let mut app = App::new(p, temp_project_path(tag));
    app.loaded = true;
    app.note_terminal_width(AREA_W);
    app
}

fn mouse(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

fn track_bar(app: &App) -> (ratatui::layout::Rect, u16, u16, u16) {
    let area = ratatui::layout::Rect::new(0, 0, AREA_W, AREA_H);
    let timeline = frame_areas(area, app).timeline;
    let inner = Block::bordered().inner(timeline);
    let gutter = if app.project.timeline.tracks.len() > 1 {
        TRACK_GUTTER_W
    } else {
        0
    };
    let bar_x = inner.x + gutter;
    let bar_w = inner.width - gutter;
    (timeline, bar_x, bar_w, inner.y)
}

fn drag(app: &mut App, from_col: u16, to_col: u16, row: u16) {
    let area = ratatui::layout::Rect::new(0, 0, AREA_W, AREA_H);
    assert!(handle_mouse(
        app,
        mouse(MouseEventKind::Down(MouseButton::Left), from_col, row),
        area
    ));
    assert!(handle_mouse(
        app,
        mouse(MouseEventKind::Drag(MouseButton::Left), to_col, row),
        area
    ));
    assert!(handle_mouse(
        app,
        mouse(MouseEventKind::Up(MouseButton::Left), to_col, row),
        area
    ));
}

#[test]
fn a_drag_produces_the_same_segment_range_as_the_keys_and_pins_both_ends() {
    let mut keys = four_clip_app("drag-keys");
    let fake = FakeMpv::new();
    keys.playhead = 4.0; // inside segment 1 (3..6)
    handle_key(&mut keys, &fake, key('v'));
    handle_key(&mut keys, &fake, key('j')); // next cut: segment 2 (6..9)

    let mut dragged = four_clip_app("drag-mouse");
    let (_, bar_x, bar_w, row) = track_bar(&dragged);
    let view = dragged.timeline_viewport(bar_w);
    let down_col = bar_x + view.col(4.0, bar_w);
    let up_col = bar_x + view.col(8.0, bar_w);
    drag(&mut dragged, down_col, up_col, row);

    assert_eq!(
        super::super::keys::visual::selection(&dragged),
        super::super::keys::visual::selection(&keys),
        "the drag and keys select the same inclusive segment range"
    );
    assert_eq!(
        super::super::keys::visual::selection(&dragged),
        Some((0, 1, 2)),
        "the pressed and released segments are both inclusive endpoints"
    );
    match (&dragged.mode, &keys.mode) {
        (Mode::Visual(a), Mode::Visual(b)) => assert_eq!(a, b),
        other => panic!("expected both visual: {other:?}"),
    }
    assert!(
        dragged.message.contains("2 segment(s)"),
        "{}",
        dragged.message
    );

    // Render the full frame and pin the selected cells' first/last columns to
    // the same Viewport::col values as the clip edges (middle two segments).
    let mut term = Terminal::new(TestBackend::new(AREA_W, AREA_H)).unwrap();
    term.draw(|f| render(f, &dragged)).unwrap();
    let buf = term.backend().buffer().clone();
    let (_, x0, width, row_y) = track_bar(&dragged);
    let view = dragged.timeline_viewport(width);
    let lo = x0 + view.col(3.0, width);
    let hi = x0 + view.col(9.0, width) - 1;
    let yellow: Vec<u16> = (0..AREA_W)
        .filter(|&x| buf[(x, row_y)].bg == Color::Yellow)
        .collect();
    assert_eq!(
        yellow.first().copied(),
        Some(lo),
        "selection starts at segment 1's Viewport::col"
    );
    assert_eq!(
        yellow.last().copied(),
        Some(hi),
        "selection ends at segment 2's Viewport::col - 1"
    );
    assert_eq!(yellow.len() as u16, hi - lo + 1, "one contiguous selection");
    let playhead_col = x0 + view.col(dragged.playhead, width);
    assert_eq!(
        buf[(playhead_col, row_y + 1)].symbol(),
        "▏",
        "the marker row follows the track row at the playhead column"
    );
}

#[test]
fn a_click_on_a_segment_edge_selects_the_drawn_segment() {
    // asset_project total 7 s at 30 fps, bar width 78: the 3 s cut rounds to
    // column 33. The renderer draws segment 1 (the gap) starting at column
    // 33, so clicking that first cell must select segment 1, not segment 0.
    let mut app = App::new(asset_project(), temp_project_path("drag-edge"));
    app.loaded = true;
    app.note_terminal_width(AREA_W);
    let (_, bar_x, bar_w, row) = track_bar(&app);
    let view = app.timeline_viewport(bar_w);
    let edge = view.col(3.0, bar_w);
    let area = ratatui::layout::Rect::new(0, 0, AREA_W, AREA_H);
    assert!(handle_mouse(
        &mut app,
        mouse(MouseEventKind::Down(MouseButton::Left), bar_x + edge, row),
        area
    ));
    assert!(handle_mouse(
        &mut app,
        mouse(MouseEventKind::Up(MouseButton::Left), bar_x + edge, row),
        area
    ));
    assert_eq!(
        super::super::keys::visual::selection(&app),
        Some((0, 1, 1)),
        "the drawn first cell of the gap is segment 1"
    );
}

#[test]
fn a_failed_click_on_an_empty_track_does_not_extend_an_existing_selection() {
    let mut p = asset_project();
    p.timeline.add_track(TrackKind::Video); // empty track 1
    let mut app = App::new(p, temp_project_path("drag-empty"));
    app.loaded = true;
    app.note_terminal_width(AREA_W);
    app.mode = Mode::Visual(VisualState {
        track: 0,
        anchor: 1,
        cursor: 1,
    });
    let (_, bar_x, bar_w, row0) = track_bar(&app);
    let area = ratatui::layout::Rect::new(0, 0, AREA_W, AREA_H);
    let view = app.timeline_viewport(bar_w);
    let col = bar_x + view.col(1.0, bar_w); // over segment 0 on track 0
    let empty_row = row0 + 1;
    assert!(!handle_mouse(
        &mut app,
        mouse(MouseEventKind::Down(MouseButton::Left), col, empty_row),
        area
    ));
    assert_eq!(app.message, "nothing to select");
    assert!(!handle_mouse(
        &mut app,
        mouse(MouseEventKind::Up(MouseButton::Left), col, empty_row),
        area
    ));
    assert_eq!(
        super::super::keys::visual::selection(&app),
        Some((0, 1, 1)),
        "the failed press must not let Up rewrite the old track selection"
    );
    assert_eq!(app.message, "nothing to select");
}

#[test]
fn a_press_and_release_without_drag_extends_to_the_release_segment() {
    let mut app = four_clip_app("drag-release");
    let (_, bar_x, bar_w, row) = track_bar(&app);
    let view = app.timeline_viewport(bar_w);
    let down_col = bar_x + view.col(1.0, bar_w); // segment 0
    let up_col = bar_x + view.col(7.0, bar_w); // segment 2
    let area = ratatui::layout::Rect::new(0, 0, AREA_W, AREA_H);
    assert!(handle_mouse(
        &mut app,
        mouse(MouseEventKind::Down(MouseButton::Left), down_col, row),
        area
    ));
    assert!(handle_mouse(
        &mut app,
        mouse(MouseEventKind::Up(MouseButton::Left), up_col, row),
        area
    ));
    assert_eq!(
        super::super::keys::visual::selection(&app),
        Some((0, 0, 2)),
        "Up without an intervening Drag still applies the release column"
    );
}

#[test]
fn up_with_modifiers_still_ends_the_drag() {
    let mut app = four_clip_app("drag-mod-up");
    let (_, bar_x, bar_w, row) = track_bar(&app);
    let view = app.timeline_viewport(bar_w);
    let down_col = bar_x + view.col(1.0, bar_w);
    let up_col = bar_x + view.col(7.0, bar_w);
    let area = ratatui::layout::Rect::new(0, 0, AREA_W, AREA_H);
    assert!(handle_mouse(
        &mut app,
        mouse(MouseEventKind::Down(MouseButton::Left), down_col, row),
        area
    ));
    let mut up = mouse(MouseEventKind::Up(MouseButton::Left), up_col, row);
    up.modifiers = KeyModifiers::SHIFT;
    assert!(handle_mouse(&mut app, up, area));
    assert!(
        app.mouse_drag.is_none(),
        "a modified release disarms the drag"
    );
    let selection = super::super::keys::visual::selection(&app);
    // A stray plain Up afterwards must not materialize a stale gesture.
    assert!(!handle_mouse(
        &mut app,
        mouse(MouseEventKind::Up(MouseButton::Left), down_col, row),
        area
    ));
    assert_eq!(super::super::keys::visual::selection(&app), selection);
}

#[test]
fn a_cancelled_drag_cannot_extend_a_new_visual_selection() {
    let mut app = four_clip_app("drag-cancel");
    let fake = FakeMpv::new();
    let (_, bar_x, bar_w, row) = track_bar(&app);
    let view = app.timeline_viewport(bar_w);
    let area = ratatui::layout::Rect::new(0, 0, AREA_W, AREA_H);
    let down_col = bar_x + view.col(1.0, bar_w); // segment 0
    let drag_col = bar_x + view.col(7.0, bar_w); // segment 2
    assert!(handle_mouse(
        &mut app,
        mouse(MouseEventKind::Down(MouseButton::Left), down_col, row),
        area
    ));
    handle_key(
        &mut app,
        &fake,
        crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Esc,
            crossterm::event::KeyModifiers::NONE,
        ),
    );
    assert!(matches!(app.mode, Mode::Normal), "{:?}", app.mode);
    handle_key(&mut app, &fake, key('v')); // re-enter Visual on track 0
    let before = super::super::keys::visual::selection(&app);
    assert!(!handle_mouse(
        &mut app,
        mouse(MouseEventKind::Drag(MouseButton::Left), drag_col, row),
        area
    ));
    assert!(!handle_mouse(
        &mut app,
        mouse(MouseEventKind::Up(MouseButton::Left), drag_col, row),
        area
    ));
    assert_eq!(
        super::super::keys::visual::selection(&app),
        before,
        "a cancelled gesture leaves the new Visual selection alone"
    );
}

#[test]
fn a_drag_on_the_second_track_resolves_through_the_gutter_and_row_window() {
    let mut p = asset_project();
    p.timeline.video_track_mut().unwrap().segments = (1..=4).map(|id| seg_clip(id, 3)).collect();
    let ti = p.timeline.add_track(TrackKind::Video);
    p.timeline.tracks[ti].segments = vec![seg_clip(7, 3), seg_clip(8, 3)];
    let mut app = App::new(p, temp_project_path("drag-second"));
    app.loaded = true;
    app.note_terminal_width(AREA_W);
    assert_eq!(ti, 1);
    app.active_track = 0;

    let (timeline, bar_x, bar_w, row0) = track_bar(&app);
    let area = ratatui::layout::Rect::new(0, 0, AREA_W, AREA_H);
    let inner = Block::bordered().inner(timeline);
    let row1 = row0 + 1;
    let view = app.timeline_viewport(bar_w);
    // The same column maps to the second track's segment when pressed there.
    let hit = hit_test(timeline, &app, bar_x + view.col(1.0, bar_w), row1)
        .expect("second track row is hittable");
    assert_eq!(hit.track, 1);
    assert_eq!(
        hit_test(timeline, &app, inner.x, row1),
        None,
        "the label gutter is not a timeline column"
    );
    let col = bar_x + view.col(1.0, bar_w);
    assert!(handle_mouse(
        &mut app,
        mouse(MouseEventKind::Down(MouseButton::Left), col, row1),
        area
    ));
    assert_eq!(app.active_track, 1, "the pressed track becomes active");
    assert_eq!(
        super::super::keys::visual::selection(&app),
        Some((1, 0, 0)),
        "the selection is the second track's first segment"
    );
}

#[test]
fn mouse_drag_is_ignored_outside_selectable_modes_and_areas() {
    let mut app = four_clip_app("drag-ignore");
    let (timeline, bar_x, bar_w, row) = track_bar(&app);
    let area = ratatui::layout::Rect::new(0, 0, AREA_W, AREA_H);
    let view = app.timeline_viewport(bar_w);
    let col = bar_x + view.col(1.0, bar_w);
    let marker_row = row + 1;

    assert!(!handle_mouse(
        &mut app,
        mouse(MouseEventKind::Down(MouseButton::Left), col, marker_row),
        area
    ));
    assert!(matches!(app.mode, Mode::Normal));

    app.mode = Mode::Command("x".into());
    assert!(!handle_mouse(
        &mut app,
        mouse(MouseEventKind::Down(MouseButton::Left), col, row),
        area
    ));
    assert!(matches!(app.mode, Mode::Command(_)));

    // Right button never selects.
    app.mode = Mode::Normal;
    assert!(!handle_mouse(
        &mut app,
        mouse(MouseEventKind::Down(MouseButton::Right), col, row),
        area
    ));
    assert!(matches!(app.mode, Mode::Normal));
    let _ = timeline;
}
