use clap::Subcommand;

/// Project-file maintenance.
#[derive(Debug, Subcommand)]
pub(crate) enum ProjectCmd {
    /// Convert a v25/v26/v28/v29/v30 project to v31 (anchors, sync default, effect keys/colours)
    Migrate,
}
