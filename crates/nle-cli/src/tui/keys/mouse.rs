//! Mouse drag selection on the timeline. The press resolves a cell to the
//! track and segment under the pointer through the same `Viewport` and row
//! layout as the renderer; dragging extends the Visual range with the same
//! inclusive segment state the keys use.

use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use nle_core::secs_f64;
use ratatui::layout::Rect;

use super::super::panels::frame_areas;
use super::super::panels::timeline::{TimelineHit, hit_test};
use super::super::{App, Mode, VisualState};
use super::select_active_track;

pub(crate) fn handle_mouse(app: &mut App, mouse: MouseEvent, area: Rect) -> bool {
    match mouse.kind {
        MouseEventKind::Up(MouseButton::Left) => finish_gesture(app, mouse, area),
        MouseEventKind::Down(MouseButton::Left) if mouse.modifiers.is_empty() => {
            start_or_extend(app, mouse, area)
        }
        MouseEventKind::Drag(MouseButton::Left) if mouse.modifiers.is_empty() => {
            extend_drag(app, mouse, area)
        }
        _ => false,
    }
}

fn finish_gesture(app: &mut App, mouse: MouseEvent, area: Rect) -> bool {
    let Some(track) = app.mouse_drag else {
        return false;
    };
    if !matches!(app.mode, Mode::Visual(st) if st.track == track) {
        app.mouse_drag = None;
        return false;
    }
    // A release always ends the gesture, even with a modifier held: keep it
    // armed while extending to the release column (a terminal may coalesce
    // the last motion into Up), then clear and finish.
    let handled = extend_drag(app, mouse, area);
    app.mouse_drag = None;
    if handled {
        finish_drag(app);
    }
    handled
}

fn start_or_extend(app: &mut App, mouse: MouseEvent, area: Rect) -> bool {
    // A new press always starts a fresh gesture; a failed press leaves no
    // drag armed for a later release.
    app.mouse_drag = None;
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
    app.mouse_drag = Some(hit.track);
    true
}

fn extend_drag(app: &mut App, mouse: MouseEvent, area: Rect) -> bool {
    let Some(state) = (match &app.mode {
        Mode::Visual(st) if app.mouse_drag == Some(st.track) => Some(*st),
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

/// Resolve the bar column to the segment whose drawn cells contain it,
/// using the same `Viewport::col` boundary columns as `draw_track_row`.
fn segment_at(app: &App, hit: &TimelineHit) -> Option<usize> {
    let track = app.project.timeline.track(hit.track)?;
    if track.segments.is_empty() {
        return None;
    }
    let view = hit.view;
    let view_end = view.start + view.span;
    let mut cum = 0.0;
    for (index, segment) in track.segments.iter().enumerate() {
        let start = cum;
        cum += secs_f64(&segment.duration());
        if start >= view_end - 1e-9 {
            break;
        }
        let start_x = if index == 0 {
            0
        } else {
            view.col(start, hit.width)
        };
        let end_x = if cum >= view_end - 1e-9 {
            hit.width
        } else {
            view.col(cum, hit.width)
        };
        if hit.column >= start_x && hit.column < end_x {
            return Some(index);
        }
    }
    // A shorter track is padded with a synthetic trailing gap; mirror
    // `enter_visual` by resolving that tail to the last real segment.
    Some(track.segments.len().saturating_sub(1))
}
