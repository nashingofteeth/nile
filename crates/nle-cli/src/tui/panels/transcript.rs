//! The transcript text-edit panel: numbered words with source times and the
//! mapped timeline range on the target track. The selected word range is
//! highlighted; the panel holds its own cursor so timeline motions cannot
//! steal `j`/`k` from text selection.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use nle_core::format_seconds;
use nle_core::track_label;
use nle_core::transcript_edit::{WordSelection, map_transcript_selection};

use super::super::{App, Mode};

pub(crate) fn render_transcript(f: &mut Frame, area: Rect, app: &App) {
    let Some(state) = (match &app.mode {
        Mode::Transcript(state) => Some(state),
        _ => None,
    }) else {
        return;
    };
    let track = track_label(&app.project, state.track);
    let block = Block::bordered().title(format!(
        " transcript {} · asset #{} · {track} ",
        state.hash, state.transcript.asset
    ));
    let inner = block.inner(area);
    f.render_widget(block, area);
    if state.transcript.words.is_empty() {
        f.render_widget(Paragraph::new("no words in this transcript"), inner);
        return;
    }
    let (first_word, last_word) = state.selection();
    let rows = inner.height as usize;
    let scroll = state.cursor.saturating_sub(rows.saturating_sub(1));
    let mut lines = Vec::new();
    for (index, word) in state
        .transcript
        .words
        .iter()
        .enumerate()
        .skip(scroll)
        .take(rows)
    {
        let mapped = match map_transcript_selection(
            &app.project,
            state.track,
            &state.transcript,
            WordSelection::word(index),
        ) {
            Ok(ranges) => ranges_label(&ranges),
            Err(nle_core::transcript_edit::TranscriptEditError::NoTimelineRange { .. }) => {
                "not on timeline".to_string()
            }
            Err(error) => format!("map error: {}", error.user_message()),
        };
        let selected = (first_word..=last_word).contains(&index);
        let cursor = index == state.cursor;
        let marker = match (cursor, selected) {
            (true, _) => ">",
            (false, true) => "*",
            (false, false) => " ",
        };
        let text = format!(
            "{marker} {:>4}  {}..{}  {:<18}  {}",
            index + 1,
            format_seconds(&word.start),
            format_seconds(&word.end),
            mapped,
            word.text
        );
        let style = if cursor {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        } else if selected {
            Style::default().fg(Color::White).bg(Color::DarkGray)
        } else {
            Style::default()
        };
        lines.push(Line::from(Span::styled(text, style)));
    }
    f.render_widget(Paragraph::new(lines), inner);
}

fn ranges_label(ranges: &[nle_core::transcript_edit::MappedRange]) -> String {
    ranges
        .iter()
        .map(|range| {
            format!(
                "{}..{}",
                format_seconds(&range.start),
                format_seconds(&range.end)
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}
