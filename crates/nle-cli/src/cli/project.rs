use clap::Subcommand;

/// Project-file maintenance.
#[derive(Debug, Subcommand)]
pub(crate) enum ProjectCmd {
    /// Convert a v25/v26/v28/v29/v30/v31/v32/v33/v34/v35/v36/v37 project to v38 (anchors, sync default, effect keys/colours, fade owners, adjustment layers, link ids, matte effects, image matte options, nested sequences)
    Migrate,
}
