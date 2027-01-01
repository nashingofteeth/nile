use std::path::PathBuf;

use clap::Subcommand;

/// The operator skill bundled with the binary: print it or install it into a
/// host agent's skill directory.
#[derive(Debug, Subcommand)]
pub(crate) enum SkillCmd {
    /// Print the bundled SKILL.md to stdout
    Print,
    /// Install SKILL.md and its references into a host agent skill directory
    Install {
        /// Target skill directory (default: $XDG_CONFIG_HOME/opencode/skills/nile,
        /// else ~/.config/opencode/skills/nile)
        #[arg(long, value_name = "DIR")]
        dir: Option<PathBuf>,
    },
}
