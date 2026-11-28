use clap::Subcommand;

/// Media-pool subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum MediaCmd {
    /// List pooled assets and how many clips use each
    Ls,
    /// Remove an unused asset from the pool
    Rm {
        /// Asset id (from `nile media ls`)
        id: u32,
    },
}
