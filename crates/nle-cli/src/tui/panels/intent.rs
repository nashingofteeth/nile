//! The intent-review panel: a row per proposal and the selected brief.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use nle_core::IntentState;
use nle_protocol::IntentSummary;

use super::super::App;
use super::super::intent::intents_sel;

pub(crate) fn render_intents(f: &mut Frame, area: Rect, app: &App) {
    let block = Block::bordered().title(" intents ");
    let inner = block.inner(area);
    f.render_widget(block, area);
    let Some(state) = (match &app.mode {
        super::super::Mode::Intents(state) => Some(state),
        _ => None,
    }) else {
        return;
    };
    if state.items.is_empty() {
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "no intents — experts propose through intent.propose",
                Style::default().fg(Color::DarkGray),
            ))),
            inner,
        );
        return;
    }
    let sel = intents_sel(app).unwrap_or(0);
    let height = inner.height as usize;
    let scroll = if height == 0 {
        0
    } else {
        sel.saturating_sub(height.saturating_sub(1))
    };
    let mut rows: Vec<Line> = state
        .items
        .iter()
        .enumerate()
        .map(|(i, intent)| {
            let text = format!(
                " #{:<3} {:<9} {:<12} seq {:<3} {}",
                intent.id,
                state_label(intent.state),
                format!("{}/{}", intent.expert, intent.expert_version),
                intent.sequence,
                shorten(&intent.title, 40)
            );
            let style = if i == sel {
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            Line::from(Span::styled(text, style))
        })
        .collect();
    if let Some(intent) = state.items.get(sel) {
        rows.push(Line::from(""));
        if !intent.brief.is_empty() {
            rows.push(Line::from(Span::styled(
                format!("  {}", shorten(&intent.brief, 96)),
                Style::default().fg(Color::Yellow),
            )));
        }
        rows.push(Line::from(Span::styled(
            format!(
                "  {} action(s) · {} expectation(s) · {} · base rev {}",
                intent.actions,
                intent.expectations,
                approval_label(intent),
                intent.base_revision
            ),
            Style::default().fg(Color::DarkGray),
        )));
        if let Some(alternate) = &intent.alternate {
            let target = if alternate.sequence == 0 {
                "new sequence".to_string()
            } else {
                format!("seq {}", alternate.sequence)
            };
            let plan = if alternate.sequence_plan {
                " · sequence step"
            } else {
                ""
            };
            rows.push(Line::from(Span::styled(
                format!(
                    "  alternate: {target} · {} action(s) · {} expectation(s){plan}",
                    alternate.actions, alternate.expectations
                ),
                Style::default().fg(Color::DarkGray),
            )));
        }
    }
    f.render_widget(
        Paragraph::new(rows).scroll((scroll.min(u16::MAX as usize) as u16, 0)),
        inner,
    );
}

fn state_label(state: IntentState) -> &'static str {
    match state {
        IntentState::Draft => "draft",
        IntentState::Proposed => "proposed",
        IntentState::Approved => "approved",
        IntentState::Applied => "applied",
        IntentState::Rejected => "rejected",
        IntentState::Superseded => "superseded",
    }
}

fn approval_label(intent: &IntentSummary) -> String {
    if intent.approval.skipped {
        "skipped".to_string()
    } else if matches!(intent.state, IntentState::Approved | IntentState::Applied) {
        "approved".to_string()
    } else if !intent.approval.required {
        "approval not required".to_string()
    } else {
        "needs approval".to_string()
    }
}

fn shorten(text: &str, max: usize) -> String {
    let mut s: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        s.push('…');
    }
    s
}
