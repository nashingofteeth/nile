use clap::Subcommand;

/// Media-group subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum GroupCmd {
    /// List groups, their parts and group end
    Ls,
    /// Remove a media group by id (undoable)
    Rm {
        /// Group id (from `nile group ls`)
        id: u32,
    },
}
