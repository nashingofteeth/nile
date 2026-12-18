use crate::cmd::export::QualityPreset;
use clap::Subcommand;
use nle_core::jobs::BatchId;
use std::path::PathBuf;

fn batch_id(raw: &str) -> Result<BatchId, String> {
    BatchId::parse(raw).map_err(str::to_string)
}

/// Durable job subcommands. Every one talks to the running server: the queue
/// and its single writer live there, not in a one-shot process.
#[derive(Debug, Subcommand)]
pub(crate) enum JobCmd {
    /// List jobs, oldest first
    Ls {
        /// List only jobs in this batch
        #[arg(long, value_name = "ID", value_parser = batch_id)]
        batch: Option<BatchId>,
    },
    /// Print one job as JSON
    Show {
        /// Job id (from `nile job ls`)
        id: u64,
    },
    /// Follow a job's progress until it reaches a terminal state
    Watch {
        /// Job id (from `nile job ls`)
        id: u64,
    },
    /// Drop a queued job, or kill the running export
    Cancel {
        /// Job id (from `nile job ls`)
        #[arg(required_unless_present = "batch")]
        id: Option<u64>,
        /// Cancel every non-terminal job in this batch
        #[arg(long, value_name = "ID", value_parser = batch_id, conflicts_with = "id")]
        batch: Option<BatchId>,
    },
    /// Delete a terminal job's record and snapshot
    Rm {
        /// Job id (from `nile job ls`)
        id: u64,
    },
    /// Delete old terminal job records (queued and running jobs are kept)
    Prune {
        /// Keep this many of the newest terminal jobs
        #[arg(long, value_name = "N")]
        keep: u64,
        /// Also require a job to be at least this many days old
        #[arg(long, value_name = "DAYS")]
        older_than: Option<u64>,
        /// Apply retention only to jobs in this batch
        #[arg(long, value_name = "ID", value_parser = batch_id)]
        batch: Option<BatchId>,
    },
    /// Snapshot the project and queue an export
    Submit {
        /// Output file (relative paths resolve against the current directory;
        /// an existing file is refused)
        #[arg(short, long, value_name = "FILE")]
        output: PathBuf,
        /// Sequence to render (default: the server's active sequence)
        #[arg(long, value_name = "ID")]
        sequence: Option<u32>,
        /// Quality tier: preview, balanced, max (default: the sequence's)
        #[arg(long, value_enum)]
        preset: Option<QualityPreset>,
        /// Override the tier's quality (0-51, lower = better)
        #[arg(long, value_parser = clap::value_parser!(u8).range(0..=51))]
        crf: Option<u8>,
        /// Override the encoder's own preset (x264 names or SVT-AV1 number)
        #[arg(long)]
        encoder_preset: Option<String>,
        /// Optional batch id/group to record on the job
        #[arg(long, value_name = "ID", value_parser = batch_id)]
        batch: Option<BatchId>,
    },
    /// Queue one export per sequence into a directory as one batch
    Batch {
        /// Directory for the renders (created if missing; an existing render
        /// file is refused)
        #[arg(long, value_name = "DIR")]
        output_dir: PathBuf,
        /// Batch id/group (default: generated for this invocation)
        #[arg(long, value_name = "ID", value_parser = batch_id)]
        batch: Option<BatchId>,
        /// Render only these sequences, in this order (default: every sequence)
        #[arg(long, value_name = "ID")]
        sequence: Vec<u32>,
        /// Quality tier: preview, balanced, max (default: each sequence's)
        #[arg(long, value_enum)]
        preset: Option<QualityPreset>,
        /// Override the tier's quality (0-51, lower = better)
        #[arg(long, value_parser = clap::value_parser!(u8).range(0..=51))]
        crf: Option<u8>,
        /// Override the encoder's own preset (x264 names or SVT-AV1 number)
        #[arg(long)]
        encoder_preset: Option<String>,
    },
}
