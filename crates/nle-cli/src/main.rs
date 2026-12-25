//! nile (alias nle) — a terminal-native NLE.
//!
//! M2 status: interactive editor — TUI dashboard, mpv monitor, vim keys,
//! instant EDL preview. Project file, media pool, timeline, and export
//! landed in M0/M1.

mod log;
#[cfg(feature = "tui")]
mod mpv;
mod preview;
mod proxy;
#[cfg(feature = "tui")]
mod rex;
// Keyframe timestamps back the pool's J/K keys; `cache prune` uses
// `cache_prune`, so the module itself is TUI-only.
#[cfg(feature = "tui")]
mod keyframes;
#[cfg(feature = "tui")]
mod tui;
// Timeline filmstrips back the video rows; `cache prune` uses `cache_prune`.
#[cfg(feature = "tui")]
mod filmstrip;
// Asset thumbnails back the pool preview; `cache prune` uses `cache_prune`.
#[cfg(feature = "tui")]
mod thumbnails;
// Waveform peaks back the timeline's audio row; `cache prune` uses
// `cache_prune`.
#[cfg(feature = "tui")]
mod waveform;
// The analysis sidecar host and the hidden analyzer child.
mod analysis;

// `say!`/`say_err!` are imported by path via `pub(crate) use`; order is irrelevant.
mod cache_prune;
mod cmd;
mod history_view;
mod jobs;
mod mcp;
mod serve;
mod session;

mod cli;
mod dispatch;

/// Print a line, tolerating a closed consumer (`nile show | head`). Rust
/// ignores `SIGPIPE`, so `say!` *panics* on the broken pipe; a Unix
/// tool should just stop talking. Same syntax as `say!` — all CLI
/// output goes through here. (A genuine write failure, e.g. a full disk,
/// is swallowed too: the exit status stays the command's, not the
/// terminal's.)
macro_rules! say {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), $($arg)*);
    }};
}
pub(crate) use say;

/// `say!` for warnings (stderr).
macro_rules! say_err {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($arg)*);
    }};
}
pub(crate) use say_err;

pub(crate) use cli::{
    ActionCmd, AnalysisCmd, AnnotationCmd, CacheCmd, Cli, Cmd, GroupCmd, IntentCmd, JobCmd,
    MediaCmd, SequenceCmd, TrackCmd,
};

#[cfg(test)]
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
#[cfg(test)]
use clap::Parser;
use nle_core::edit;
use nle_core::{Action, Seconds, Target, parse_rate};
#[cfg(feature = "tui")]
use nle_ffmpeg::Encoder;
#[cfg(test)]
use nle_ffmpeg::RawProbe;

use cmd::check::cmd_annotation_check;
use cmd::detect::{DetectArgs, cmd_detect_edits};
use cmd::export::{ExportOptions, cmd_export};
use cmd::export_otio::cmd_export_otio;
use cmd::history::cmd_history;
use cmd::import::{
    AtemImport, EdlImport, OtioImport, cmd_import, cmd_import_atem, cmd_import_edl, cmd_import_otio,
};
use cmd::media::{cmd_probe, cmd_trim};
#[cfg(feature = "tui")]
use cmd::project::cmd_edit;
use cmd::project::{
    cmd_add, cmd_annotation_ls, cmd_cache, cmd_default, cmd_edl, cmd_group, cmd_init, cmd_media_ls,
    cmd_report, cmd_seek, cmd_sequence, cmd_show, cmd_track_ls,
};
use cmd::{cli_index, run_cli_action};
use dispatch::{
    dispatch_analysis_commands, dispatch_export_commands, dispatch_frame_commands,
    dispatch_import_commands, dispatch_pre_project, dispatch_project_data_commands,
    dispatch_session_commands,
};

// ------------------------------------------------------------ action mapping

/// The user-facing text for a model error. Track numbers are 1-based in
/// the CLI and the TUI (`v1`, `a1`), so the model's 0-based index is
/// translated here — one place, so the two front-ends agree.
pub(crate) fn edit_message(e: &edit::EditError) -> String {
    match e {
        edit::EditError::TrackNotFound(n) => format!("no track #{}", n + 1),
        other => other.to_string(),
    }
}

/// Parse argv with the schema-aware long version (clap's derive `version`
/// only knows the package version).
fn parse_cli(argv: Vec<std::ffi::OsString>) -> Cli {
    use clap::{CommandFactory, FromArgMatches};
    // `long_version` needs a `'static` string; leak the one built at startup.
    let long: &'static str = Box::leak(cli::long_version().into_boxed_str());
    let command = Cli::command().long_version(long);
    let matches = command.get_matches_from(argv);
    Cli::from_arg_matches(&matches).unwrap_or_else(|error| error.exit())
}

fn main() -> Result<()> {
    let argv: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let cli = parse_cli(argv.clone());
    let cwd = std::env::current_dir()?;
    if dispatch_pre_project(&cli, &cwd)? {
        return Ok(());
    }
    let project = match cli.project.clone() {
        Some(project) => project,
        None => cmd::project::resolve_default_project(&cwd)?,
    };
    // Process-bound commands and queries dispatch here; every edit-shaped
    // command falls through to the action catalog below — the same
    // executor (and undo history) the TUI uses.
    if dispatch_session_commands(&cli, &project)?
        || dispatch_project_data_commands(&cli, &project)?
        || dispatch_analysis_commands(&cli, &project)?
        || dispatch_frame_commands(&cli, &project)?
        || dispatch_import_commands(&cli, &project)?
        || dispatch_export_commands(&cli, &project)?
    {
        return Ok(());
    }
    // Everything else is an edit: run it through the shared `:cmd` grammar.
    // `remove` and `speed` keep a tiny typed adapter because their CLI
    // positionals are ordered differently from the `:` spellings; every other
    // verb is parsed exactly as the TUI parses it.
    let action = catalog_action(&cli, &argv).map_err(anyhow::Error::msg)?;
    run_cli_action(&project, &action)
}

/// The catalog action a CLI [`Cmd`] names. `remove` and `speed` keep a tiny
/// typed adapter because their CLI positionals are ordered differently from
/// the `:` spellings; every other verb is parsed by the shared grammar.
fn catalog_action(cli: &Cli, argv: &[std::ffi::OsString]) -> Result<Action, String> {
    match &cli.command {
        Cmd::Remove { id, ripple } => Ok(Action::Delete {
            track: 0,
            target: Target::Clip(
                nle_core::SegmentId::new(*id)
                    .map_err(|e| format!("--id: {e}"))?
                    .get(),
            ),
            ripple: *ripple,
        }),
        Cmd::Speed { id, rate, track } => Ok(Action::SetSpeed {
            track: cli_index(*track, "--track")?,
            clip: nle_core::SegmentId::new(*id)
                .map_err(|e| format!("--id: {e}"))?
                .get(),
            rate: parse_speed_arg(rate).map_err(|e| e.to_string())?,
        }),
        _ => shared_action(argv),
    }
}

/// The action verb and its already-split tokens from the process argv. The
/// global `--project`/`-p` flag is stripped wherever clap allowed it; `--`
/// and everything after it stays for the grammar to treat as positional.
fn action_tokens(argv: &[std::ffi::OsString]) -> Result<(String, Vec<String>), String> {
    let mut tokens = Vec::new();
    let mut i = 1;
    let mut positional_only = false;
    while i < argv.len() {
        let arg = argv[i]
            .to_str()
            .ok_or_else(|| "command arguments must be UTF-8".to_string())?;
        if arg == "--" {
            positional_only = true;
        } else if !positional_only {
            if arg == "-p" || arg == "--project" {
                i += 2;
                continue;
            }
            if arg.starts_with("--project=") || (arg.starts_with("-p") && arg.len() > 2) {
                i += 1;
                continue;
            }
        }
        tokens.push(arg.to_string());
        i += 1;
    }
    if tokens.is_empty() {
        return Err("internal: not an action".to_string());
    }
    Ok((tokens.remove(0), tokens))
}

/// Parse a catalog verb with the `:cmd` grammar. The CLI has no playhead to
/// default from; `ParseDefaults` is already track 0 (CLI track 1) and no
/// clip.
fn shared_action(argv: &[std::ffi::OsString]) -> Result<Action, String> {
    let (verb, tokens) = action_tokens(argv)?;
    nle_core::action::parse_tokens(&verb, tokens, &nle_core::action::ParseDefaults::default())
        .map_err(|e| e.to_string())
}

// ------------------------------------------------------------ project cmds

/// `--fps` accepts `n/d`, a decimal NTSC rate, or a whole number.
pub(crate) fn parse_fps_arg(s: &str) -> Result<Seconds> {
    let rate = match parse_rate(s) {
        Some(rate) => rate,
        None => match s {
            "23.976" => Seconds::new(24000, 1001),
            "29.97" => Seconds::new(30000, 1001),
            "59.94" => Seconds::new(60000, 1001),
            _ => {
                let n: i64 = s.parse().with_context(|| {
                    format!("invalid --fps {s:?} (try 30000/1001, 29.97, or 24)")
                })?;
                Seconds::from_integer(n)
            }
        },
    };
    if rate <= Seconds::from_integer(0) {
        bail!("--fps must be positive (got {s:?})");
    }
    Ok(rate)
}

/// A speed is a positive percentage (`100` = normal, `50` = half, `200` = 2×).
/// The `:cmd` grammar parses the same argument through the same function.
fn parse_speed_arg(s: &str) -> Result<Seconds> {
    nle_core::SpeedPercent::parse(s)
        .map(nle_core::SpeedPercent::rate)
        .map_err(|e| anyhow::anyhow!(e.to_string()))
}

// ------------------------------------------------------------ media cmds (M0)

// ------------------------------------------------------------ trim (M0)

#[cfg(test)]
mod tests;
