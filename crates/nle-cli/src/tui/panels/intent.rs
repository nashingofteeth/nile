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
    let mut rows: Vec<Line> = Vec::new();
    for (i, intent) in state.items.iter().enumerate() {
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
        rows.push(Line::from(Span::styled(text, style)));
        if i == sel {
            push_details(&mut rows, intent);
        }
    }
    let height = inner.height as usize;
    let details = rows.len().saturating_sub(state.items.len());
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

fn push_details(rows: &mut Vec<Line>, intent: &IntentSummary) {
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
