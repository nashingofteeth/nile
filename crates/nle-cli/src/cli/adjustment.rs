use clap::Subcommand;

/// Adjustment-layer subcommands: add a transparent effect layer on a video
/// track. The shared `:cmd` grammar validates every value; clap only carries
/// the surface so `--help` lists the flags and the CLI and TUI spellings
/// cannot drift.
#[derive(Debug, Subcommand)]
pub(crate) enum AdjustmentCmd {
    /// Add a transparent adjustment layer with an empty effect stack on a
    /// video track (ripples the track)
    Add {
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
    },
}
