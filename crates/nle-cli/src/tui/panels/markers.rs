//! The marker panel: the active sequence's point markers in timeline order.
//! The row under the playhead is highlighted and Enter edits it, so the panel
//! follows timeline navigation instead of owning a cursor of its own.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, Wrap};

use nle_core::{Annotation, AnnotationKind, AnnotationStatus, secs_f64};

use super::super::motion::half_frame;
use super::super::state::MarkerComposer;
use super::super::{App, Mode};

pub(crate) fn render_markers(f: &mut Frame, area: Rect, app: &App) {
    let block = Block::bordered().title(" markers ");
    let inner = block.inner(area);
    f.render_widget(block, area);
    let Some(state) = (match &app.mode {
        Mode::Markers(state) => Some(state),
        _ => None,
    }) else {
        return;
    };

    if let Some(composer) = &state.composer {
        render_composer(f, inner, app, composer);
        return;
    }

    let sequence = app.project.active_id();
    let mut markers: Vec<&Annotation> = app
        .project
        .annotations_for(sequence)
        .filter(|annotation| matches!(annotation.kind, AnnotationKind::Marker { .. }))
        .collect();
    if markers.is_empty() {
        f.render_widget(
            Paragraph::new(vec![
                Line::from(Span::styled(
                    format!("no markers on sequence #{sequence}"),
                    Style::default().fg(Color::DarkGray),
                )),
                Line::from("a adds one at the playhead"),
            ]),
            inner,
        );
        return;
    }
    markers.sort_by(|a, b| {
        marker_start(app, a)
            .unwrap_or(f64::INFINITY)
            .total_cmp(&marker_start(app, b).unwrap_or(f64::INFINITY))
            .then_with(|| a.id.cmp(&b.id))
    });

    let half = half_frame(&app.project);
    let current = markers.iter().position(|annotation| {
        marker_start(app, annotation).is_some_and(|at| (at - app.playhead).abs() <= half)
    });
    let selection = state
        .sel
        .and_then(|id| markers.iter().position(|annotation| annotation.id == id))
        .or(current);
    // Keep the selected row (or the next/current marker) in view.
    let focus = selection
        .or_else(|| {
            markers.iter().position(|annotation| {
                marker_start(app, annotation).is_some_and(|at| at >= app.playhead - half)
            })
        })
        .unwrap_or(markers.len() - 1);
    let list_view = inner.height as usize;
    let scroll = focus.saturating_sub(list_view.saturating_sub(1));

    let mut rows: Vec<Line> = Vec::new();
    for (index, annotation) in markers.iter().enumerate().skip(scroll).take(list_view) {
        let at = marker_start(app, annotation)
            .map(clock)
            .unwrap_or_else(|| "?".to_string());
        let title = annotation.text().unwrap_or("(bare marker)");
        let resolved = annotation.status == AnnotationStatus::Resolved;
        let selected = selection == Some(index);
        let text = format!(
            "{} {} {:>7}  {}{}",
            if selected { ">" } else { " " },
            if resolved { "✓" } else { "◆" },
            at,
            title,
            if resolved { "  (resolved)" } else { "" }
        );
        let style = if selected {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        } else if resolved {
            Style::default().fg(Color::DarkGray)
        } else {
            Style::default()
        };
        rows.push(Line::from(Span::styled(text, style)));
    }
    f.render_widget(Paragraph::new(rows), inner);
}

fn render_composer(f: &mut Frame, area: Rect, app: &App, composer: &MarkerComposer) {
    let (label, text) = match composer {
        MarkerComposer::New { at, text } => (format!("new marker — {}", clock(*at)), text),
        MarkerComposer::Edit { id, text } => (
            format!("edit marker #{id} — {}", marker_at_label(app, *id)),
            text,
        ),
    };
    let lines = vec![
        Line::from(format!("{label} (paused — timestamp frozen)")),
        Line::from(Span::styled(
            format!("{text}▏"),
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )),
    ];
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), area);
}

fn marker_at_label(app: &App, id: u32) -> String {
    app.project
        .annotation(id)
        .and_then(|annotation| app.project.annotation_span(annotation))
        .map(|(start, _)| clock(secs_f64(&start)))
        .unwrap_or_else(|| "missing".to_string())
}

fn marker_start(app: &App, annotation: &Annotation) -> Option<f64> {
    app.project
        .annotation_span(annotation)
        .map(|(start, _)| secs_f64(&start))
}

fn clock(seconds: f64) -> String {
    let seconds = seconds.max(0.0);
    format!(
        "{}:{:02}",
        (seconds / 60.0).floor() as u64,
        (seconds % 60.0).floor() as u64
    )
}
