//! Mouse drag selection on the timeline. The press resolves a cell to the
//! track and segment under the pointer through the same `Viewport` and row
//! layout as the renderer; dragging extends the Visual range with the same
//! inclusive segment state the keys use.

use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use nle_core::grid_time;
use ratatui::layout::Rect;

use super::super::panels::frame_areas;
use super::super::panels::timeline::{TimelineHit, hit_test};
use super::super::{App, Mode, VisualState};
use super::select_active_track;

pub(crate) fn handle_mouse(app: &mut App, mouse: MouseEvent, area: Rect) -> bool {
    if !mouse.modifiers.is_empty() {
        return false;
    }
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => start_or_extend(app, mouse, area),
        MouseEventKind::Drag(MouseButton::Left) => extend_drag(app, mouse, area),
        MouseEventKind::Up(MouseButton::Left) => {
            let handled = matches!(app.mode, Mode::Visual(_));
            if handled {
                extend_drag(app, mouse, area);
                finish_drag(app);
            }
            handled
        }
        _ => false,
    }
}

fn start_or_extend(app: &mut App, mouse: MouseEvent, area: Rect) -> bool {
    if !matches!(app.mode, Mode::Normal | Mode::Visual(_)) {
        return false;
    }
    let timeline = frame_areas(area, app).timeline;
    let Some(hit) = hit_test(timeline, app, mouse.column, mouse.row) else {
        return false;
    };
    let Some(index) = segment_at(app, &hit) else {
        app.set_message("nothing to select");
        return false;
    };
    if app.active_track != hit.track {
        select_active_track(app, hit.track);
    }
    app.pending = crate::tui::Pending::None;
    app.count = None;
    app.mode = Mode::Visual(VisualState {
        track: hit.track,
        anchor: index,
        cursor: index,
    });
    true
}

fn extend_drag(app: &mut App, mouse: MouseEvent, area: Rect) -> bool {
    let Some(state) = (match &app.mode {
        Mode::Visual(st) => Some(*st),
        _ => None,
    }) else {
        return false;
    };
    let timeline = frame_areas(area, app).timeline;
    let Some(mut hit) = hit_test(timeline, app, mouse.column, mouse.row) else {
        return false;
    };
    // A drag keeps the track it started on even if the pointer wanders over
    // another row; only the horizontal column extends the range.
    hit.track = state.track;
    let Some(index) = segment_at(app, &hit) else {
        return true;
    };
    if index != state.cursor {
        app.mode = Mode::Visual(VisualState {
            cursor: index,
            ..state
        });
    }
    true
}

fn finish_drag(app: &mut App) {
    let Some(state) = (match &app.mode {
        Mode::Visual(st) => Some(*st),
        _ => None,
    }) else {
        return;
    };
    let count = state.anchor.abs_diff(state.cursor) + 1;
    app.set_message(&format!("visual — {count} segment(s)"));
}

fn segment_at(app: &App, hit: &TimelineHit) -> Option<usize> {
    let track = app.project.timeline.track(hit.track)?;
    if track.segments.is_empty() {
        return None;
    }
    let raw = hit.view.time_at_col(hit.column, hit.width);
    let t = grid_time(app.project.fps.as_ref(), raw);
    track
        .index_at(t)
        .or_else(|| (t >= track.end()).then_some(track.segments.len().saturating_sub(1)))
}
