//! The `text` verb: add a rendered text title or edit one's text/style.
//!
//! Style flags are typed at the grammar boundary — colours parse to `Rgb`,
//! size to an integer percent, alignment/position to enums — so no ffmpeg
//! filter syntax ever reaches the model.

use crate::timeline::{Rgb, TextAlign, TextPosition, TextStyle};

use super::super::{Action, TextLen};
use super::values::{opt_i64, opt_time, opt_u32, parse_at, parse_target, parse_track};
use super::{Flags, ParseDefaults, ParseError};

/// Parse `:text add …` / `:text set …`.
pub(super) fn parse(f: &mut Flags, d: &ParseDefaults) -> Result<Action, ParseError> {
    let sub = f
        .positional()
        .ok_or_else(|| ParseError::Invalid("usage: :text add|set …".to_string()))?;
    match sub.as_str() {
        "add" => add(f, d),
        "set" => set(f, d),
        other => Err(ParseError::Invalid(format!(
            ":text expects add|set, got {other:?}"
        ))),
    }
}

const STYLE_FLAGS: &str = "[--size-pct N] [--color #rrggbb] [--background #rrggbb|none] \
     [--box-color #rrggbb|none] [--align left|center|right] \
     [--position top|center|bottom] [--font PATH]";

fn add(f: &mut Flags, d: &ParseDefaults) -> Result<Action, ParseError> {
    let text = f.positional().ok_or_else(|| {
        ParseError::Invalid(format!(
            "usage: :text add TEXT --at T [--dur T | --frames N] [--track N] {STYLE_FLAGS}"
        ))
    })?;
    let at = parse_at(f, d)?;
    let len = match (opt_i64(f, "frames")?, opt_time(f, "dur")?) {
        (Some(_), Some(_)) => {
            return Err(ParseError::Invalid(
                "use either --frames N or --dur T".to_string(),
            ));
        }
        (Some(n), None) => TextLen::Frames(n),
        (None, Some(s)) => TextLen::Seconds(s),
        (None, None) => {
            return Err(ParseError::Invalid(
                "text needs a length — pass --dur T or --frames N".to_string(),
            ));
        }
    };
    match len {
        TextLen::Frames(n) if n < 1 => {
            return Err(ParseError::Invalid(
                "a text needs at least one frame".to_string(),
            ));
        }
        TextLen::Seconds(s) if s <= 0.0 => {
            return Err(ParseError::Invalid(
                "a text needs a positive length".to_string(),
            ));
        }
        _ => {}
    }
    let track = parse_track(f, d)?;
    let style = parse_style(f)?;
    f.finish(&format!(
        ":text add TEXT --at T [--dur T | --frames N] [--track N] {STYLE_FLAGS}"
    ))?;
    Ok(Action::AddText {
        track,
        at,
        len,
        text,
        style,
    })
}

fn set(f: &mut Flags, d: &ParseDefaults) -> Result<Action, ParseError> {
    let text = f.positional().ok_or_else(|| {
        ParseError::Invalid(format!(
            "usage: :text set TEXT (--clip N | --at T | --seg N) [--track N] {STYLE_FLAGS}"
        ))
    })?;
    let target = parse_target(f, d, "which text to edit")?;
    let track = parse_track(f, d)?;
    let style = parse_style(f)?;
    f.finish(&format!(
        ":text set TEXT (--clip N | --at T | --seg N) [--track N] {STYLE_FLAGS}"
    ))?;
    Ok(Action::SetText {
        track,
        target,
        text,
        style,
    })
}

fn parse_style(f: &mut Flags) -> Result<TextStyle, ParseError> {
    let mut style = TextStyle::default();
    if let Some(size) = opt_u32(f, "size-pct")? {
        style.size_pct = size;
    }
    if let Some(color) = f.take("color") {
        style.color = parse_rgb(&color, "--color")?;
    }
    if let Some(background) = f.take("background") {
        style.background = parse_optional_rgb(&background, "--background")?;
    }
    if let Some(box_color) = f.take("box-color") {
        style.box_color = parse_optional_rgb(&box_color, "--box-color")?;
    }
    if let Some(align) = f.take("align") {
        style.align = match align.as_str() {
            "left" => TextAlign::Left,
            "center" => TextAlign::Center,
            "right" => TextAlign::Right,
            other => {
                return Err(ParseError::Invalid(format!(
                    "--align expects left|center|right, got {other:?}"
                )));
            }
        };
    }
    if let Some(position) = f.take("position") {
        style.position = match position.as_str() {
            "top" => TextPosition::Top,
            "center" => TextPosition::Center,
            "bottom" => TextPosition::Bottom,
            other => {
                return Err(ParseError::Invalid(format!(
                    "--position expects top|center|bottom, got {other:?}"
                )));
            }
        };
    }
    if let Some(font) = f.take("font") {
        style.font = Some(font);
    }
    if let Some(why) = style.validation_error() {
        return Err(ParseError::Invalid(why));
    }
    Ok(style)
}

fn parse_rgb(value: &str, flag: &str) -> Result<Rgb, ParseError> {
    Rgb::parse(value)
        .ok_or_else(|| ParseError::Invalid(format!("{flag} expects #rrggbb, got {value:?}")))
}

fn parse_optional_rgb(value: &str, flag: &str) -> Result<Option<Rgb>, ParseError> {
    if value == "none" {
        return Ok(None);
    }
    parse_rgb(value, flag).map(Some)
}
