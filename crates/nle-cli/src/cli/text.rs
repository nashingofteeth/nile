use clap::Subcommand;

/// Text subcommands: add a rendered title or edit one's text/style.
///
/// The shared `:cmd` grammar validates every value; clap only carries the
/// surface so `--help` lists the flags and the CLI and TUI spellings cannot
/// drift.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Subcommand)]
pub(crate) enum TextCmd {
    /// Add a rendered text title on a video track (ripples the track)
    Add {
        /// The text to render (newlines are line breaks)
        text: String,
        /// Timeline position (seconds or timecode)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        at: String,
        /// Length in frames
        #[arg(long, allow_negative_numbers = true)]
        frames: Option<i64>,
        /// Length as a time (alternative to --frames)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        dur: Option<String>,
        /// Track number (1-based; default 1)
        #[arg(long, default_value_t = 1)]
        track: usize,
        /// Font size as a percentage of the frame height (1..=100)
        #[arg(long)]
        size_pct: Option<u32>,
        /// Glyph colour, #rrggbb
        #[arg(long)]
        color: Option<String>,
        /// Opaque full-frame background colour, #rrggbb|none (default: transparent)
        #[arg(long)]
        background: Option<String>,
        /// Filled box colour behind the glyphs, #rrggbb|none (default: none)
        #[arg(long)]
        box_color: Option<String>,
        /// Horizontal alignment: left|center|right
        #[arg(long)]
        align: Option<String>,
        /// Vertical position: top|center|bottom
        #[arg(long)]
        position: Option<String>,
        /// Explicit font file path
        #[arg(long, allow_hyphen_values = true)]
        font: Option<String>,
    },
    /// Edit a text segment's content and style (replaces the style wholesale)
    Set {
        /// The new text
        text: String,
        /// Edit the text with this id
        #[arg(long)]
        clip: Option<u32>,
        /// Edit the text under this timeline position
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        at: Option<String>,
        /// Edit the text at this 0-based segment index
        #[arg(long)]
        seg: Option<usize>,
        /// Track number (1-based; default 1)
        #[arg(long, default_value_t = 1)]
        track: usize,
        /// Font size as a percentage of the frame height (1..=100)
        #[arg(long)]
        size_pct: Option<u32>,
        /// Glyph colour, #rrggbb
        #[arg(long)]
        color: Option<String>,
        /// Opaque full-frame background colour, #rrggbb|none (default: transparent)
        #[arg(long)]
        background: Option<String>,
        /// Filled box colour behind the glyphs, #rrggbb|none (default: none)
        #[arg(long)]
        box_color: Option<String>,
        /// Horizontal alignment: left|center|right
        #[arg(long)]
        align: Option<String>,
        /// Vertical position: top|center|bottom
        #[arg(long)]
        position: Option<String>,
        /// Explicit font file path
        #[arg(long, allow_hyphen_values = true)]
        font: Option<String>,
    },
}
