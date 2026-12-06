//! The watch/review panel: every sequence, the active sequence's notes, and
//! the modal note line. Playback stays in the monitor.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use nle_core::{AnnotationKind, secs_f64};

use super::super::{App, Mode};

pub(crate) fn render_watch(f: &mut Frame, area: Rect, app: &App) {
    let block = Block::bordered().title(" watch ");
    let inner = block.inner(area);
    f.render_widget(block, area);
    let Some(state) = (match &app.mode {
        Mode::Watch(state) => Some(state),
        _ => None,
    }) else {
        return;
    };

    if let Some(note) = &state.note {
        let lines = vec![
            Line::from("note (paused — timestamp frozen)"),
            Line::from(Span::styled(
                format!("{note}▏"),
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(
                "enter save · esc cancel",
                Style::default().fg(Color::DarkGray),
            )),
        ];
        f.render_widget(Paragraph::new(lines), inner);
        return;
    }

    if app.project.sequences.is_empty() {
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "no sequences",
                Style::default().fg(Color::DarkGray),
            ))),
            inner,
        );
        return;
    }

    let active = app.project.active_id();
    let list_view = (inner.height as usize).saturating_sub(3).max(1);
    let scroll = state.sel.saturating_sub(list_view.saturating_sub(1));
    let mut rows: Vec<Line> = Vec::new();
    for (index, sequence) in app
        .project
        .sequences
        .iter()
        .enumerate()
        .skip(scroll)
        .take(list_view)
    {
        let selected = index == state.sel;
        let is_active = sequence.id == active;
        let notes = app
            .project
            .annotations_for(sequence.id)
            .filter(|annotation| {
                matches!(
                    annotation.kind,
                    AnnotationKind::Note { .. } | AnnotationKind::Marker { .. }
                )
            })
            .count();
        let text = format!(
            "{} #{:<2} {}  {:>5}  {} note(s)",
            if is_active { ">" } else { " " },
            sequence.id,
            shorten(&sequence.name, 28),
            clock(secs_f64(&sequence.timeline.end())),
            notes
        );
        let style = if selected {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        } else if is_active {
            Style::default().fg(Color::Cyan)
        } else {
            Style::default()
        };
        rows.push(Line::from(Span::styled(text, style)));
    }

    rows.push(Line::from(""));
    rows.push(Line::from(Span::styled(
        format!("feedback · #{active}"),
        Style::default().fg(Color::DarkGray),
    )));
    let mut log: Vec<Line> = Vec::new();
    for annotation in app.project.annotations_for(active) {
        let text = match &annotation.kind {
            AnnotationKind::Note { text } => text,
            AnnotationKind::Marker { text } => text.as_deref().unwrap_or("(marker)"),
            AnnotationKind::Expectation { .. } => continue,
        };
        let at = app
            .project
            .annotation_span(annotation)
            .map(|(start, _)| clock(secs_f64(&start)))
            .unwrap_or_else(|| "source".into());
        log.push(Line::from(format!("  {at:>5}  {text}")));
    }
    if log.is_empty() {
        log.push(Line::from(Span::styled(
            "  (no notes — a adds one)",
            Style::default().fg(Color::DarkGray),
        )));
    }
    let remaining = (inner.height as usize).saturating_sub(rows.len());
    let skip = log.len().saturating_sub(remaining);
    rows.extend(log.into_iter().skip(skip));
    f.render_widget(Paragraph::new(rows), inner);
}

fn clock(seconds: f64) -> String {
    let seconds = seconds.max(0.0);
    format!(
        "{}:{:02}",
        (seconds / 60.0).floor() as u64,
        (seconds % 60.0).floor() as u64
    )
}

fn shorten(text: &str, max: usize) -> String {
    let mut value: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        value.push('…');
    }
    value
}
