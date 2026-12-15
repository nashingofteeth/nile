//! The settings panel: the active sequence's editable settings plus a
//! read-only summary (fps/canvas/project counts).

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use super::super::settings::SETTING_FIELDS;
use super::super::{App, Mode};

pub(crate) fn render_settings(f: &mut Frame, area: Rect, app: &App) {
    let title = match &app.mode {
        Mode::Settings(_) => {
            let sequence = app.project.active_sequence();
            format!(" settings — sequence #{} {} ", sequence.id, sequence.name)
        }
        _ => " settings ".to_string(),
    };
    let block = Block::bordered().title(title);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let Mode::Settings(state) = &app.mode else {
        return;
    };
    let sel = state.sel.min(SETTING_FIELDS.len() - 1);
    let mut lines: Vec<Line> = Vec::new();
    for (index, field) in SETTING_FIELDS.iter().enumerate() {
        let style = if index == sel {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        } else if field.editable() {
            Style::default()
        } else {
            Style::default().fg(Color::DarkGray)
        };
        let note = if field.editable() {
            ""
        } else {
            "  (read-only)"
        };
        lines.push(Line::from(Span::styled(
            format!(" {:<10} {}{note}", field.label(), field.value(app)),
            style,
        )));
    }
    let height = inner.height as usize;
    let scroll = sel.saturating_sub(height.saturating_sub(1));
    f.render_widget(
        Paragraph::new(lines).scroll((scroll.min(u16::MAX as usize) as u16, 0)),
        inner,
    );
}
