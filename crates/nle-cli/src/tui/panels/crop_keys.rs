//! The effect-keyframe list: one row per authored key of any effect kind,
//! the selected one highlighted, with the sequence time the key lands on.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use nle_core::action::EffectKeyParams;
use nle_core::time::format_seconds;
use nle_core::timeline::Ease;

use crate::tui::keys::crop_keys::effect_key_rows;

use super::super::helpers::fx_target_by_id;
use super::super::{App, Mode};

pub(crate) fn render_effect_keys(f: &mut Frame, area: Rect, app: &App) {
    let Mode::EffectKeys(state) = &app.mode else {
        return;
    };
    let target = fx_target_by_id(&app.project, state.clip);
    let title = match target.and_then(|t| {
        t.effects
            .get(state.effect)
            .map(|e| (t.id, t.kind, e.kind()))
    }) {
        Some((id, target_kind, kind)) => format!(" {kind} keys → {target_kind} #{id} "),
        None => " effect keys ".to_string(),
    };
    let block = Block::bordered().title(title);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let Some(target) = target else {
        return;
    };
    let Some(effect) = target.effects.get(state.effect) else {
        return;
    };
    let rows = effect_key_rows(effect);
    if rows.is_empty() {
        f.render_widget(
            Paragraph::new("no keys yet").style(Style::default().fg(Color::DarkGray)),
            inner,
        );
        return;
    }
    let sel = state.sel.min(rows.len() - 1);
    let origin = effect.origin();
    let mut lines: Vec<Line> = Vec::new();
    for (index, key) in rows.iter().enumerate() {
        let style = if index == sel {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        };
        let local = key.at - origin;
        let ease = match key.ease {
            Ease::Linear => "linear",
            Ease::Smoothstep => "smoothstep",
        };
        let line = format!(
            " {:>2}  {:>8} s  {}  {ease}",
            index + 1,
            format_seconds(&local),
            key_params_details(&key.params)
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

/// The per-kind parameter summary shown after the time column.
fn key_params_details(params: &EffectKeyParams) -> String {
    match params {
        EffectKeyParams::Crop { x, y, w, h } => {
            format!("x {x:.2} y {y:.2} w {w:.2} h {h:.2}")
        }
        EffectKeyParams::Scale { w, h } => format!("w {w:.2}% h {h:.2}%"),
        EffectKeyParams::Offset { x, y } => format!("x {x:.2}% y {y:.2}%"),
        EffectKeyParams::Matte {
            x,
            y,
            w,
            h,
            feather,
        } => format!("x {x:.2} y {y:.2} w {w:.2} h {h:.2} feather {feather:.2}%"),
        EffectKeyParams::Eq {
            brightness,
            contrast,
            saturation,
            temperature,
            tint,
            highlights,
            shadows,
        } => {
            let mut out = format!("b {brightness:.2} c {contrast:.2} s {saturation:.2}");
            if *temperature != nle_core::timeline::EQ_TEMPERATURE_NEUTRAL {
                out.push_str(&format!(" t {temperature:.0}K"));
            }
            if *tint != 0.0 {
                out.push_str(&format!(" tint {tint:.2}"));
            }
            if *highlights != 0.0 {
                out.push_str(&format!(" hi {highlights:.2}"));
            }
            if *shadows != 0.0 {
                out.push_str(&format!(" sh {shadows:.2}"));
            }
            out
        }
        EffectKeyParams::ImageMatte {
            path,
            channel,
            invert,
        } => {
            let mut out = format!("path {path} · channel {}", channel.as_str());
            if *invert {
                out.push_str(" · invert");
            }
            out
        }
        EffectKeyParams::Lut { path } => format!("path {path}"),
    }
}
