//! The sequence switcher panel: one row per sequence, the selected row's
//! details below it, and an empty state.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use super::super::sequences::{sequences_sel, visible_rows};
use super::super::{App, Mode};

pub(crate) fn render_sequences(f: &mut Frame, area: Rect, app: &App) {
    let (query, goto) = match &app.mode {
        Mode::Sequences(state) => (state.query.clone(), state.goto),
        _ => (None, None),
    };
    let mut title = " sequences ".to_string();
    if let Some(query) = &query {
        title = format!(" sequences  /{query} ");
    }
    if let Some(number) = goto {
        title = format!("{}→ #{number} ", title.trim_end_matches(' ')).replace("  ", " ");
    }
    let block = Block::bordered().title(title);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let Mode::Sequences(state) = &app.mode else {
        return;
    };
    if state.rows.is_empty() {
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "no sequences — :sequence add NAME",
                Style::default().fg(Color::DarkGray),
            ))),
            inner,
        );
        return;
    }
    let visible = visible_rows(state);
    if visible.is_empty() {
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                format!("no sequences match /{}", query.unwrap_or_default()),
                Style::default().fg(Color::DarkGray),
            ))),
            inner,
        );
        return;
    }

    let active = app.project.active_id();
    let sel = sequences_sel(app).unwrap_or(0);
    let mut rows: Vec<Line> = Vec::new();
    for (index, row) in visible.iter().enumerate() {
        let style = if index == sel {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        } else if row.id == active {
            Style::default().fg(Color::Cyan)
        } else {
            Style::default()
        };
        rows.push(Line::from(Span::styled(row.line.clone(), style)));
        if index == sel {
            for detail in row.details.lines() {
                rows.push(Line::from(Span::styled(
                    format!("  {detail}"),
                    Style::default().fg(Color::DarkGray),
                )));
            }
        }
    }
    let height = inner.height as usize;
    let details = rows.len().saturating_sub(visible.len());
    let selected_end = sel + 1 + details;
    let scroll = if height == 0 {
        0
    } else {
        // Show the selected row and as much of its details as fits; when the
        // details are taller than the panel, keep the selected row on top.
        selected_end.saturating_sub(height).min(sel)
    };
    f.render_widget(
        Paragraph::new(rows).scroll((scroll.min(u16::MAX as usize) as u16, 0)),
        inner,
    );
}
