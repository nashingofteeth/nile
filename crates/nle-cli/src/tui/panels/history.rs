//! The history panel: `●` applied, `○` redo, with a `now` divider, position,
//! age, actor and description per row.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use nle_core::HistoryEntryState;

use super::super::history::history_sel;
use super::super::{App, Mode};
use crate::history_view::{REDO_DIVIDER, actor_label, now_ms, relative_age};

pub(crate) fn render_history(f: &mut Frame, area: Rect, app: &App) {
    let block = Block::bordered().title(" history ");
    let inner = block.inner(area);
    f.render_widget(block, area);
    let Mode::History(state) = &app.mode else {
        return;
    };
    if state.entries.is_empty() {
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                format!("no history for sequence #{}", state.sequence),
                Style::default().fg(Color::DarkGray),
            ))),
            inner,
        );
        return;
    }

    let now = now_ms();
    let sel = history_sel(app).unwrap_or(0);
    let mut rows = Vec::with_capacity(state.entries.len() + 1);
    let mut selected_row = 0;
    let mut shown_redo = false;
    for (index, entry) in state.entries.iter().enumerate() {
        if entry.state == HistoryEntryState::Undone && !shown_redo {
            rows.push(Line::from(Span::styled(
                REDO_DIVIDER,
                Style::default().fg(Color::DarkGray),
            )));
            shown_redo = true;
        }
        if index == sel {
            selected_row = rows.len();
        }
        let (marker, label) = match entry.state {
            HistoryEntryState::Done => ("●", "done"),
            HistoryEntryState::Undone => ("○", "redo"),
        };
        let actor = actor_label(&entry.provenance.actor);
        let text = format!(
            "{marker} #{:<3} {label:<4} {:>4} {:<20} {}",
            entry.position,
            relative_age(now, entry.provenance.at),
            short(&actor, 20),
            entry.desc
        );
        let style = if index == sel {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        };
        rows.push(Line::from(Span::styled(text, style)));
    }

    let height = inner.height as usize;
    let scroll = if height == 0 {
        0
    } else {
        selected_row.saturating_sub(height.saturating_sub(1))
    };
    f.render_widget(
        Paragraph::new(rows).scroll((scroll.min(u16::MAX as usize) as u16, 0)),
        inner,
    );
}

fn short(text: &str, max: usize) -> String {
    let mut s: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        s.push('…');
    }
    s
}
