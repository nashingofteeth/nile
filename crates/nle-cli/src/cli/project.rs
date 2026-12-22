use clap::Subcommand;

/// Project-file maintenance.
#[derive(Debug, Subcommand)]
pub(crate) enum ProjectCmd {
    /// Convert a v25/v26/v28/v29/v30/v31/v32 project to v33 (anchors, sync default, effect keys/colours, fade owners, adjustment layers)
    Migrate,
}
