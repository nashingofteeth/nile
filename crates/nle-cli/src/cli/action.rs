use std::path::PathBuf;

use clap::Subcommand;

/// Action-batch front door: preview/apply the protocol batch JSON, or print
/// the canonical wire examples from the action catalog.
#[derive(Debug, Subcommand)]
pub(crate) enum ActionCmd {
    /// Preview a protocol batch against the project without writing anything
    Preview {
        /// Batch JSON file, or `-` for stdin
        #[arg(long, value_name = "FILE", default_value = "-")]
        file: PathBuf,
        /// Print the protocol outcome as JSON (including the structural diff)
        #[arg(long)]
        json: bool,
        /// Override the undo anchor (seconds or timecode)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        from: Option<String>,
        /// Override the CAS base revision (default: the batch's base_revision,
        /// else the live revision)
        #[arg(long, value_name = "N")]
        revision: Option<u64>,
    },
    /// Apply a protocol batch as one undo step and save once
    Apply {
        /// Batch JSON file, or `-` for stdin
        #[arg(long, value_name = "FILE", default_value = "-")]
        file: PathBuf,
        /// Print the protocol outcome as JSON (created ids, diff, warnings)
        #[arg(long)]
        json: bool,
        /// Override the undo anchor (seconds or timecode)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        from: Option<String>,
        /// Override the CAS base revision (default: the batch's base_revision,
        /// else the live revision)
        #[arg(long, value_name = "N")]
        revision: Option<u64>,
    },
    /// Print one canonical wire example per action slot
    Catalog {
        /// Print a JSON array of `Action::sample_actions()`
        #[arg(long)]
        json: bool,
    },
}
