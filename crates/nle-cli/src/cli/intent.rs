use clap::Subcommand;

/// Human-facing intent commands. Experts propose through `intent.propose`;
/// a person reviews, approves/skips, and applies here (or in `:intent`).
#[derive(Debug, Subcommand)]
pub(crate) enum IntentCmd {
    /// List stored intents
    Ls {
        /// Print the full intent records as JSON
        #[arg(long)]
        json: bool,
        /// Only intents targeting this sequence
        #[arg(long, value_name = "ID")]
        sequence: Option<u32>,
    },
    /// Show one intent: brief, typed work, approval and artifacts
    Show {
        /// Intent id (from `nile intent ls`)
        id: u64,
        /// Print the raw intent JSON
        #[arg(long)]
        json: bool,
    },
    /// Preview an intent's diff, expectation verdicts and evidence without applying
    Preview {
        /// Intent id to preview
        id: u64,
        /// Print the preview evidence as JSON
        #[arg(long)]
        json: bool,
    },
    /// Approve an intent (human only)
    Approve {
        /// Intent id to approve
        id: u64,
    },
    /// Skip approval under the policy (human, or a named policy actor)
    Skip {
        /// Intent id to skip
        id: u64,
        /// Named policy id (must exist and name this expert)
        #[arg(long)]
        policy: Option<String>,
        /// Why approval was skipped
        #[arg(long, default_value = "reviewed")]
        reason: String,
    },
    /// Reject an intent (human only)
    Reject {
        /// Intent id to reject
        id: u64,
        /// Why it was rejected
        #[arg(long, default_value = "")]
        reason: String,
    },
    /// Apply a proposed, approved or skipped intent as one undoable edit
    Apply {
        /// Intent id to apply
        id: u64,
        /// Apply against this revision (default: the live project's)
        #[arg(long, value_name = "REV")]
        base_revision: Option<u64>,
    },
}
