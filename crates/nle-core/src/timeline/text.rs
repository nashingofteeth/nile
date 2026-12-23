//! Text segments: rendered titles on a video track, not annotations.
//!
//! Style is typed data — colours are byte triples, size is an integer percent
//! of the frame height, alignment/position are enums — so no user value is
//! ever an ffmpeg filter expression. The renderer turns these fields into
//! `drawtext` options; the model only validates ranges.

use serde::{Deserialize, Serialize};

use crate::time::Seconds;

/// Longest accepted text, in bytes. A title is a few lines of prose, not a
/// script; the cap keeps a project file and the export's textfile bounded.
pub const MAX_TEXT_BYTES: usize = 4096;

/// An 8-bit sRGB colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgb {
    /// Red channel.
    pub r: u8,
    /// Green channel.
    pub g: u8,
    /// Blue channel.
    pub b: u8,
}

impl Rgb {
    /// White — the default glyph colour and default dip color.
    pub const WHITE: Self = Self {
        r: 255,
        g: 255,
        b: 255,
    };

    /// Black — a dip through black.
    pub const BLACK: Self = Self { r: 0, g: 0, b: 0 };

    /// Parse `#rrggbb` or `rrggbb` (case-insensitive).
    pub fn parse(input: &str) -> Option<Self> {
        let hex = input.trim().strip_prefix('#').unwrap_or(input.trim());
        if hex.len() != 6 || !hex.is_ascii() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let byte = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).ok();
        Some(Self {
            r: byte(0)?,
            g: byte(2)?,
            b: byte(4)?,
        })
    }

    /// `rrggbb` (no `#`) — the spelling ffmpeg filter options expect.
    pub fn hex(&self) -> String {
        format!("{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }

    /// ffmpeg's `0x`-prefixed colour spelling.
    pub fn ffmpeg_hex(&self) -> String {
        format!("0x{}", self.hex())
    }
}

/// Horizontal alignment of the text block inside the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    /// Left edge.
    Left,
    /// Centred (default).
    #[default]
    Center,
    /// Right edge.
    Right,
}

/// Vertical position of the text block inside the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TextPosition {
    /// Near the top edge.
    Top,
    /// Vertically centred (default).
    #[default]
    Center,
    /// Near the bottom edge.
    Bottom,
}

/// The typed look of a text segment. Defaults are a centred white title at
/// 10% of the frame height over a transparent background.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextStyle {
    /// Font size as a percentage of the frame height (`1..=100`).
    pub size_pct: u32,
    /// Glyph colour.
    pub color: Rgb,
    /// Opaque full-frame title-card background; `None` leaves the frame
    /// transparent outside the glyphs/box (over lower tracks, or black on the
    /// base track).
    pub background: Option<Rgb>,
    /// Optional filled box behind the glyphs (`drawtext`'s `box`).
    pub box_color: Option<Rgb>,
    /// Horizontal alignment.
    pub align: TextAlign,
    /// Vertical placement.
    pub position: TextPosition,
    /// Explicit font file path; `None` resolves a system font at compile time.
    pub font: Option<String>,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            size_pct: 10,
            color: Rgb::WHITE,
            background: None,
            box_color: None,
            align: TextAlign::Center,
            position: TextPosition::Center,
            font: None,
        }
    }
}

impl TextStyle {
    /// Why the style is invalid, or `None` when it is valid.
    pub fn validation_error(&self) -> Option<String> {
        if self.size_pct == 0 || self.size_pct > 100 {
            return Some(format!("text size {}% is outside 1..=100", self.size_pct));
        }
        if let Some(font) = &self.font {
            if font.trim().is_empty() {
                return Some("text font path is empty".to_string());
            }
            if font.chars().any(|c| c.is_control()) {
                return Some("text font path contains a control character".to_string());
            }
        }
        None
    }

    /// Whether the text renders on a transparent background (it needs
    /// compositing over lower tracks / black on the base track).
    pub fn is_transparent(&self) -> bool {
        self.background.is_none()
    }
}

/// A rendered title on a video track: an id, an exact duration, the text and
/// its typed style. It is a segment like a clip or a gap, so it sits in track
/// order, ripples, trims, yanks/pastes and undoes with the rest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextSegment {
    /// Segment id, unique within the sequence.
    pub id: u32,
    /// Timeline length in exact seconds.
    #[serde(with = "crate::time::rational_ser")]
    pub duration: Seconds,
    /// The rendered text (newlines are line breaks).
    pub text: String,
    /// Typed style; defaults to a centred white title.
    #[serde(default)]
    pub style: TextStyle,
}

impl TextSegment {
    /// Why the segment is invalid, or `None` when it is valid.
    pub fn validation_error(&self) -> Option<String> {
        if self.text.is_empty() {
            return Some("text is empty".to_string());
        }
        if self.text.len() > MAX_TEXT_BYTES {
            return Some(format!(
                "text is {} bytes — the limit is {MAX_TEXT_BYTES}",
                self.text.len()
            ));
        }
        if self
            .text
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t')
        {
            return Some("text contains a control character".to_string());
        }
        if self.duration <= Seconds::from_integer(0) {
            return Some("text has a non-positive duration".to_string());
        }
        self.style.validation_error()
    }
}
