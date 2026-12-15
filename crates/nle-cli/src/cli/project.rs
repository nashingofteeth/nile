use clap::Subcommand;

/// Project-file maintenance.
#[derive(Debug, Subcommand)]
pub(crate) enum ProjectCmd {
    /// Convert a v25/v26 project to v28 (anchors and the sync default)
    Migrate,
}
