use clap::{Subcommand, ValueEnum};

/// Track subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum TrackCmd {
    /// List tracks (index, kind, mute, segment count)
    Ls,
    /// Append a new track
    Add {
        /// Track kind
        #[arg(value_enum)]
        kind: TrackKindArg,
    },
    /// Toggle a track's mute flag (default: track 1)
    Mute {
        /// Track index (1-based, from `nile track ls`)
        index: Option<usize>,
    },
    /// Remove a track by index (1-based), deleting its clips
    Rm {
        /// Track index (1-based)
        index: usize,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub(crate) enum TrackKindArg {
    Video,
    Audio,
}
