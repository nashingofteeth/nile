use clap::{Subcommand, ValueEnum};

/// Track subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum TrackCmd {
    /// List tracks (index, kind, mute, sync, segment count)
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
    /// Set a track's base-ripple sync (the first video track is always synced)
    Sync {
        /// Track index (1-based, from `nile track ls`)
        index: usize,
        /// `on` follows the base track; `off` keeps this track's own time
        #[arg(value_enum)]
        state: SyncArg,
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

#[derive(Debug, Clone, Copy, ValueEnum)]
pub(crate) enum SyncArg {
    On,
    Off,
}
