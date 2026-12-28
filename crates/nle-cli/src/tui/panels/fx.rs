//! The effects panel, its per-kind form, and the transition menu.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, Wrap};

use super::super::{App, FieldKind, FxForm, Mode, TransitionFocus, fx_state, fx_target};
use super::hints_for;
/// The effects panel takes over the info pane: one row per effect, in the
/// order they apply at export. Adding asks for the values in a labelled form
/// (`render_fx_form`); applying runs the same `AddEffect` as the CLI.
pub(crate) fn render_fx(f: &mut Frame, area: Rect, app: &App) {
    use ratatui::widgets::{List, ListItem, ListState, Paragraph};
    let st = fx_state(app);
    let target = fx_target(app);
    let form = st.and_then(|s| s.form.as_ref());
    let title = match (target, form) {
        (Some(t), Some(f)) => {
            let verb = if f.editing.is_some() { "edit" } else { "new" };
            format!(" {verb} {} → {} #{} ", f.kind, t.kind, t.id)
        }
        (Some(t), None) => format!(" effects → {} #{} ", t.kind, t.id),
        (None, _) => " effects ".to_string(),
    };
    let block = Block::bordered().title(title);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let Some(target) = target else {
        f.render_widget(
            Paragraph::new("the clip is gone").style(Style::default().fg(Color::DarkGray)),
            inner,
        );
        return;
    };
    if let Some(form) = form {
        render_fx_form(f, inner, form, &hints_for(app));
        return;
    }
    if target.effects.is_empty() {
        f.render_widget(
            Paragraph::new("no effects yet").style(Style::default().fg(Color::DarkGray)),
            inner,
        );
        return;
    }
    let sel = st.map(|s| s.sel);
    let items: Vec<ListItem> = target
        .effects
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let style = if sel == Some(i) {
                Style::default().fg(Color::Black).bg(Color::Cyan)
            } else {
                Style::default()
            };
            ListItem::new(Line::from(vec![
                Span::styled(format!("{:>2}  ", i + 1), style),
                Span::styled(format!("{:<6}", e.kind()), style),
                Span::styled(e.details(), style),
            ]))
        })
        .collect();
    let mut list_state = ListState::default();
    list_state.select(sel);
    f.render_stateful_widget(List::new(items), inner, &mut list_state);
}

/// What the form's fields expect: units, ranges, and neutral values, split
/// into short lines so each fits the repo's ≲76-column hint width.
pub(crate) fn form_hint(kind: &str) -> &'static [&'static str] {
    if kind == "crop key" {
        return &[
            "crop key window %; time is clip-relative seconds (0 = clip start)",
            "x/y/w/h percentages; typed height snaps to rungs, nudged height stays",
        ];
    }
    if kind == "matte key" {
        return &[
            "matte key: ellipse window and feather percentages; time in clip seconds",
            "x/y/w/h and feather validate like the matte form",
        ];
    }
    if kind == "lut key" {
        return &[
            "lut key: clip-relative time in seconds and a non-empty LUT path",
            "lut paths hold (no crossfade) between keys",
        ];
    }
    if kind == "image-matte key" {
        return &[
            "image matte key: time, mask path, channel luma|alpha, invert toggle",
            "mask/channel/invert hold (no crossfade); invert swaps keep/hide",
        ];
    }
    if kind.ends_with(" key") {
        return &[
            "effect key: clip-relative seconds and this kind's parameters",
            "values match the effect form; enter applies",
        ];
    }
    match kind {
        "crop" => &[
            "crop window % (x/y = top-left, w/h = size)",
            "x/y shrink w/h at the edge when needed; the cut area shows below, else black",
        ],
        "scale" => &[
            "percent of the picture at this point; 100 keeps the size",
            "(below 100 reveals the track below)",
        ],
        "offset" => &[
            "percent of the distance to the edge; 0 keeps the position",
            "±100 is fully off-screen",
        ],
        "matte" => &[
            "soft elliptical alpha window: x/y/w/h percent, feather % of radius",
            "outside the feather is transparent (shows the track below, else black)",
        ],
        "eq" => &[
            "neutral: brightness 0 · contrast 1 · saturation 1",
            "temperature 6500 K · tint 0 · highlights 0 · shadows 0",
        ],
        _ => &[],
    }
}

/// The add/edit form: one labelled field per parameter, the focused value
/// highlighted, and the `hints_for` sheet underneath (the bottom keys panel
/// is suppressed while the form is open).
pub(crate) fn render_fx_form(f: &mut Frame, area: Rect, form: &FxForm, hints: &[&str]) {
    let mut lines: Vec<Line> = form
        .fields
        .iter()
        .enumerate()
        .map(|(i, field)| {
            let value = &field.value;
            let shown = if field.kind == FieldKind::Toggle {
                let on = if form.kind == "scale" && field.label == "aspect lock" {
                    form.lock
                } else {
                    field.effective().eq_ignore_ascii_case("true")
                };
                if on { "x".to_string() } else { " ".to_string() }
            } else if i == form.focus {
                format!("{value}▏")
            } else if value.is_empty() {
                "…".to_string()
            } else {
                value.clone()
            };
            let style = if i == form.focus {
                Style::default().fg(Color::Black).bg(Color::Cyan)
            } else {
                Style::default()
            };
            let label_style = Style::default().fg(Color::DarkGray);
            let mut spans = Vec::new();
            // The first letter is the jump key; underline it so the mnemonic
            // is visible without a separate key legend.
            if let Some(key) = field.key {
                let mut underlined = false;
                for ch in field.label.chars() {
                    let underlined_here = !underlined && ch.eq_ignore_ascii_case(&key);
                    if underlined_here {
                        underlined = true;
                    }
                    let style = if underlined_here {
                        label_style.add_modifier(Modifier::UNDERLINED)
                    } else {
                        label_style
                    };
                    spans.push(Span::styled(ch.to_string(), style));
                }
            } else {
                spans.push(Span::styled(field.label.to_string(), label_style));
            }
            let label_len = field.label.chars().count();
            spans.push(Span::raw(" ".repeat(12usize.saturating_sub(label_len))));
            spans.push(Span::styled(format!("[{shown}]"), style));
            if let Some(previous) = &field.previous {
                spans.push(Span::styled(
                    format!("  was {previous}"),
                    Style::default().fg(Color::DarkGray),
                ));
            }
            Line::from(spans)
        })
        .collect();
    lines.push(Line::from(""));
    // The sheet is suppressed while the form is open, so render the same
    // `hints_for` lines here: one source for the description and the keys.
    for hint in hints {
        lines.push(Line::from(*hint).style(Style::default().fg(Color::DarkGray)));
    }
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), area);
}

fn transition_kind_label(kind: nle_core::timeline::TransitionKind) -> &'static str {
    match kind {
        nle_core::timeline::TransitionKind::Dissolve => "dissolve",
        nle_core::timeline::TransitionKind::FadeBlack => "fade",
        nle_core::timeline::TransitionKind::Dip { .. } => "dip",
    }
}

fn transition_color_label(kind: nle_core::timeline::TransitionKind) -> String {
    match kind {
        nle_core::timeline::TransitionKind::Dip { color } => format!("#{}", color.hex()),
        _ => "—".to_string(),
    }
}

fn transition_row(
    label: &str,
    shown: String,
    focused: bool,
    previous: Option<String>,
) -> Line<'static> {
    let style = if focused {
        Style::default().fg(Color::Black).bg(Color::Cyan)
    } else {
        Style::default()
    };
    let mut spans = vec![
        Span::styled(format!("{label:<11}"), Style::default().fg(Color::DarkGray)),
        Span::styled(format!("[{shown}]"), style),
    ];
    if let Some(previous) = previous {
        spans.push(Span::styled(
            format!("  was {previous}"),
            Style::default().fg(Color::DarkGray),
        ));
    }
    Line::from(spans)
}

pub(crate) fn render_transition_form(f: &mut Frame, area: Rect, app: &App) {
    let Mode::Transition(form) = &app.mode else {
        return;
    };
    let block = Block::bordered().title(format!(" transition #{} ", form.id));
    let inner = block.inner(area);
    f.render_widget(block, area);
    let text_input = |text: &str, focused: bool| {
        if text.is_empty() {
            if focused {
                "▏".to_string()
            } else {
                "…".to_string()
            }
        } else if focused {
            format!("{text}▏")
        } else {
            text.to_string()
        }
    };
    let focused = |row: TransitionFocus| form.focus == row;
    let is_dip = matches!(form.kind, nle_core::timeline::TransitionKind::Dip { .. });
    let color_shown = if is_dip {
        text_input(&form.color, focused(TransitionFocus::Color))
    } else {
        "—".to_string()
    };
    let lines = vec![
        transition_row(
            "type",
            transition_kind_label(form.kind).to_string(),
            focused(TransitionFocus::Type),
            Some(transition_kind_label(form.current_kind).to_string()),
        ),
        transition_row(
            "color",
            color_shown,
            focused(TransitionFocus::Color),
            Some(transition_color_label(form.current_kind)),
        ),
        transition_row(
            "frames",
            text_input(&form.frames, focused(TransitionFocus::Frames)),
            focused(TransitionFocus::Frames),
            Some(form.current.to_string()),
        ),
        transition_row(
            "rate %",
            text_input(&form.rate, focused(TransitionFocus::Rate)),
            focused(TransitionFocus::Rate),
            Some("100".to_string()),
        ),
    ];
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), inner);
}
