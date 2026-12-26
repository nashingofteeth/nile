use clap::{Args, Subcommand};

/// Text-based edit commands over a stored transcript (`nile transcript`).
///
/// The shared core planner owns the source→timeline mapping; clap only carries
/// the command surface so `--help` lists the flags and the CLI cannot drift from
/// the TUI's `:transcript` panel.
#[derive(Debug, Subcommand)]
pub(crate) enum TranscriptCmd {
    /// Print a stored transcript's numbered words (1-based labels)
    Show {
        /// Transcript address (`t1-…`)
        #[arg(long)]
        transcript: String,
        /// Also print each word's mapped range on this 1-based track
        #[arg(long, value_name = "N")]
        track: Option<usize>,
    },
    /// Cut the selected transcript words' mapped timeline ranges
    Cut(TranscriptEditArgs),
    /// Keep only the selected transcript words (cut the unselected prefix/suffix)
    Keep(TranscriptEditArgs),
}

/// Shared selection flags for `transcript cut` and `transcript keep`.
#[derive(Debug, Args)]
pub(crate) struct TranscriptEditArgs {
    /// Transcript address (`t1-…`)
    #[arg(long)]
    pub(crate) transcript: String,
    /// 1-based inclusive word labels, FROM:TO (or one label; see `transcript show`)
    #[arg(long, value_name = "FROM:TO")]
    pub(crate) words: String,
    /// Track number (1-based; default 1)
    #[arg(long, default_value_t = 1)]
    pub(crate) track: usize,
}
