//! Text segments → `drawtext` chains.
//!
//! A text is a typed style lowered here to filter options: a flat colour (or
//! transparent `black@0.0`) base sized to the canvas, the text drawn from a
//! temp-file placeholder with `expansion=none` (so `%{...}`, quotes, colons
//! and commas stay literal), and `format=yuva420p` so transparent text can
//! overlay lower tracks. The exporter replaces the placeholders with real
//! temp paths when it writes the filter script — the compiled graph itself
//! stays a pure string (no filesystem writes at compile time beyond probing
//! the font path's existence).

use std::path::{Path, PathBuf};

use nle_core::timeline::{TextAlign, TextPosition, TextSegment, TextStyle};

use super::{CompileError, TextPayload};

/// System fonts tried in order when the style names no explicit font. No font
/// binary is bundled; a host without any of these must pass `--font`.
pub(crate) const SYSTEM_FONTS: &[&str] = &[
    // macOS
    "/System/Library/Fonts/Supplemental/Arial.ttf",
    "/System/Library/Fonts/Supplemental/Verdana.ttf",
    "/System/Library/Fonts/Helvetica.ttc",
    "/Library/Fonts/Arial.ttf",
    // Linux (Debian/Ubuntu, Fedora, Arch)
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    "/usr/share/fonts/truetype/freefont/FreeSans.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/usr/share/fonts/dejavu/DejaVuSans.ttf",
];

/// Resolve a text style's font: an explicit path must exist, otherwise the
/// first existing system candidate wins.
pub(crate) fn resolve_font(style: &TextStyle) -> Result<PathBuf, CompileError> {
    resolve_font_in(style, SYSTEM_FONTS)
}

/// The font file a text style will read when rendered: its explicit path if
/// it exists, else the first existing system candidate. Cache keys hash this
/// resolved path and its mtime so changing a system font invalidates them.
pub fn resolved_text_font(style: &TextStyle) -> Result<PathBuf, CompileError> {
    resolve_font(style)
}

pub(crate) fn resolve_font_in(
    style: &TextStyle,
    candidates: &[&str],
) -> Result<PathBuf, CompileError> {
    if let Some(font) = &style.font {
        let path = Path::new(font);
        if path.is_file() {
            return Ok(path.to_path_buf());
        }
        return Err(CompileError::MissingFont(font.clone()));
    }
    candidates
        .iter()
        .map(PathBuf::from)
        .find(|path| path.is_file())
        .ok_or(CompileError::NoSystemFont)
}

/// Pixel font size for `size_pct` of the frame height (at least 1 px).
pub(crate) fn font_pixels(height: u32, size_pct: u32) -> u32 {
    (((u64::from(height) * u64::from(size_pct)) + 50) / 100).max(1) as u32
}

fn align_name(align: TextAlign) -> &'static str {
    match align {
        TextAlign::Left => "left",
        TextAlign::Center => "center",
        TextAlign::Right => "right",
    }
}

fn position_xy(position: TextPosition, align: TextAlign) -> (&'static str, &'static str) {
    let x = match align {
        TextAlign::Left => "0",
        TextAlign::Center => "(w-text_w)/2",
        TextAlign::Right => "w-text_w",
    };
    let y = match position {
        TextPosition::Top => "0",
        TextPosition::Center => "(h-text_h)/2",
        TextPosition::Bottom => "h-text_h",
    };
    (x, y)
}

/// Escape a filter-option value for the filtergraph script. The value crosses
/// two parsers, so it takes two escapes in this order (the same rule as LUT
/// paths): the option parser reads `\` as an escape (so `\`, `:` and `'` each
/// need one), then the graph parser needs the whole value single-quoted, where
/// a literal `'` is `'\''` and quotes protect `,`, `;`, `[`, `]` and spaces.
pub(crate) fn filter_value(value: &str) -> String {
    let mut option = String::with_capacity(value.len() + 4);
    for ch in value.chars() {
        if matches!(ch, '\\' | ':' | '\'') {
            option.push('\\');
        }
        option.push(ch);
    }
    let quoted = option.replace('\'', r"'\''");
    format!("'{quoted}'")
}

/// Compile one text segment into the filter chain producing `out_label`, and
/// record its text/font payload so the exporter can substitute the tokens.
/// `preview` currently only affects nothing in drawtext (the same chain serves
/// export, proxy and stills).
#[allow(clippy::too_many_arguments)]
pub(super) fn text_chain(
    t: &TextSegment,
    width: u32,
    height: u32,
    fps_s: &str,
    duration: &str,
    payloads: &mut Vec<TextPayload>,
    out_label: &str,
) -> Result<String, CompileError> {
    let font = resolve_font(&t.style)?;
    let idx = payloads.len();
    let text_token = format!("__NILE_TEXT_{idx}__");
    let font_token = format!("__NILE_FONT_{idx}__");
    payloads.push(TextPayload {
        text_token: text_token.clone(),
        font_token: font_token.clone(),
        text: t.text.clone(),
        font: font.to_string_lossy().into_owned(),
    });

    let background = match &t.style.background {
        Some(rgb) => rgb.ffmpeg_hex(),
        None => "black@0.0".to_string(),
    };
    let px = font_pixels(height, t.style.size_pct);
    let (x, y) = position_xy(t.style.position, t.style.align);
    let mut chain = format!(
        "color=c={background}:s={width}x{height}:r={fps_s}:d={duration},format=rgba,\
         drawtext=fontfile={font_token}:textfile={text_token}:expansion=none:\
         fontsize={px}:fontcolor={color}:text_align={align}:x={x}:y={y}",
        color = t.style.color.ffmpeg_hex(),
        align = align_name(t.style.align),
    );
    if let Some(box_color) = &t.style.box_color {
        let border = (px / 8).max(2);
        chain.push_str(&format!(
            ":box=1:boxcolor={}:boxborderw={border}",
            box_color.ffmpeg_hex()
        ));
    }
    chain.push_str(&format!(",format=yuva420p[{out_label}];\n"));
    Ok(chain)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::timeline::Rgb;

    fn seg(style: TextStyle) -> TextSegment {
        TextSegment {
            id: 1,
            duration: nle_core::Seconds::from_integer(2),
            text: "Hi 'quoted' %{pts} :a,b".into(),
            style,
        }
    }

    #[test]
    fn a_system_font_list_resolves_or_reports_missing() {
        let style = TextStyle::default();
        // A candidate list that exists picks the first file.
        let existing = SYSTEM_FONTS
            .iter()
            .copied()
            .find(|p| Path::new(p).is_file());
        if let Some(path) = existing {
            let got = resolve_font_in(&style, &[path]).expect("candidate exists");
            assert_eq!(got, PathBuf::from(path));
        }
        assert!(matches!(
            resolve_font_in(&style, &["/definitely/not/a/font.ttf"]),
            Err(CompileError::NoSystemFont)
        ));
    }

    #[test]
    fn an_explicit_missing_font_is_a_typed_compile_error() {
        let style = TextStyle {
            font: Some("/definitely/not/a/font.ttf".into()),
            ..TextStyle::default()
        };
        assert!(matches!(
            resolve_font(&style),
            Err(CompileError::MissingFont(p)) if p == "/definitely/not/a/font.ttf"
        ));
    }

    #[test]
    fn size_and_position_lower_to_drawtext_options() {
        assert_eq!(font_pixels(1080, 10), 108);
        assert_eq!(font_pixels(1, 1), 1);
        assert_eq!(
            position_xy(TextPosition::Bottom, TextAlign::Right),
            ("w-text_w", "h-text_h")
        );
        assert_eq!(
            position_xy(TextPosition::Center, TextAlign::Center),
            ("(w-text_w)/2", "(h-text_h)/2")
        );
        assert_eq!(filter_value("a'b\\:c"), r"'a\'\''b\\\:c'");
    }

    #[test]
    fn a_transparent_style_lowers_to_black_alpha_and_an_opaque_one_to_its_colour() {
        let mut payloads = Vec::new();
        let font = SYSTEM_FONTS
            .iter()
            .copied()
            .find(|p| Path::new(p).is_file())
            .unwrap_or("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf");
        let style = TextStyle {
            font: Some(font.into()),
            color: Rgb { r: 255, g: 0, b: 0 },
            box_color: Some(Rgb { r: 0, g: 0, b: 255 }),
            ..TextStyle::default()
        };
        let chain = text_chain(
            &seg(style.clone()),
            320,
            240,
            "30/1",
            "2",
            &mut payloads,
            "v0",
        )
        .expect("chain");
        assert!(
            chain.contains("color=c=black@0.0:s=320x240:r=30/1:d=2,format=rgba,"),
            "{chain}"
        );
        assert!(
            chain.contains(
                "drawtext=fontfile=__NILE_FONT_0__:textfile=__NILE_TEXT_0__:expansion=none:"
            ),
            "{chain}"
        );
        assert!(
            chain.contains(
                "fontsize=24:fontcolor=0xff0000:text_align=center:x=(w-text_w)/2:y=(h-text_h)/2"
            ),
            "{chain}"
        );
        assert!(
            chain.contains(":box=1:boxcolor=0x0000ff:boxborderw=3"),
            "{chain}"
        );
        assert!(chain.ends_with(",format=yuva420p[v0];\n"), "{chain}");
        assert_eq!(payloads.len(), 1);
        assert_eq!(payloads[0].text, seg(style.clone()).text);
        assert_eq!(payloads[0].font, font);

        let opaque = TextStyle {
            background: Some(Rgb {
                r: 10,
                g: 20,
                b: 30,
            }),
            ..style
        };
        let chain =
            text_chain(&seg(opaque), 320, 240, "30/1", "2", &mut payloads, "v1").expect("chain");
        assert!(chain.contains("color=c=0x0a141e:s=320x240"), "{chain}");
        assert!(
            chain.contains("fontfile=__NILE_FONT_1__:textfile=__NILE_TEXT_1__"),
            "{chain}"
        );
    }
}
