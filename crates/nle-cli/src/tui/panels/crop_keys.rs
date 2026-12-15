//! The crop-keyframe list: one row per authored key, the selected one
//! highlighted, with the sequence time the key lands on.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use nle_core::time::format_seconds;
use nle_core::timeline::{Ease, Effect};

use super::super::helpers::{clip_by_id, clip_location};
use super::super::{App, Mode};

pub(crate) fn render_crop_keys(f: &mut Frame, area: Rect, app: &App) {
    let Mode::CropKeys(state) = &app.mode else {
        return;
    };
    let clip = clip_by_id(&app.project, state.clip);
    let title = match clip {
        Some(c) => format!(" crop keys → clip #{} ", c.id),
        None => " crop keys ".to_string(),
    };
    let block = Block::bordered().title(title);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let Some(clip) = clip else {
        return;
    };
    let Some(Effect::Crop { keys, origin, .. }) = clip.effects.get(state.effect) else {
        return;
    };
    let Some((_, _, start)) = clip_location(&app.project, state.clip) else {
        return;
    };
    if keys.is_empty() {
        f.render_widget(
            Paragraph::new("no keys yet — press a to add one at the playhead")
                .style(Style::default().fg(Color::DarkGray)),
            inner,
        );
        return;
    }
    let sel = state.sel.min(keys.len() - 1);
    let mut lines: Vec<Line> = Vec::new();
    for (index, key) in keys.iter().enumerate() {
        let style = if index == sel {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        };
        let seq = start + (key.at - *origin);
        let ease = match key.ease {
            Ease::Linear => "linear",
            Ease::Smoothstep => "smoothstep",
        };
        let line = format!(
            " {:>2}  {:>8} s  x {:.2} y {:.2} w {:.2} h {:.2}  {ease}",
            index + 1,
            format_seconds(&seq),
            key.x,
            key.y,
            key.w,
            key.h
        );
        lines.push(Line::from(Span::styled(line, style)));
    }
    let height = inner.height as usize;
    let scroll = sel.saturating_sub(height.saturating_sub(1));
    f.render_widget(
        Paragraph::new(lines).scroll((scroll.min(u16::MAX as usize) as u16, 0)),
        inner,
    );
}
