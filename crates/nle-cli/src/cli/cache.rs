use clap::Subcommand;

#[derive(Debug, Subcommand)]
pub(crate) enum CacheCmd {
    /// Delete proxy renders older than N days
    Prune {
        /// Maximum age in days (default 30)
        #[arg(long, default_value_t = 30)]
        days: u64,
        /// List what would go; remove nothing
        #[arg(long)]
        dry_run: bool,
    },
}
