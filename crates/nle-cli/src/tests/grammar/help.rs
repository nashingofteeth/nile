//! Golden snapshots of the text surface: the visible command tree and the
//! TUI's `:help`/usage text.
//!
//! This file only *enumerates* paths from `Cli::command()`; the integration
//! test `tests/help.rs` runs the real binary for each path and records what
//! `nile <path> --help` prints. That avoids guessing between clap's short and
//! long renderers, which differ by command (and by bin name).
//!
//! Two feature-keyed sets exist: the headless binary has a smaller tree.
//! `scripts/parity.sh capture` rewrites them; `check` (and ordinary
//! `cargo test`) compares. Capture needs both env markers so a stray
//! `UPDATE_PARITY` cannot rewrite the goldens during the gate.

use super::*;

use std::path::Path;
use std::path::PathBuf;

use clap::CommandFactory as _;

fn capturing() -> bool {
    std::env::var_os("UPDATE_PARITY").is_some() && std::env::var_os("PARITY_CAPTURE").is_some()
}

fn paths_name() -> &'static str {
    if cfg!(feature = "tui") {
        "cli-paths.txt"
    } else {
        "cli-paths-headless.txt"
    }
}

fn parity_file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/parity")
        .join(name)
}

fn compare_or_capture(actual: &str, name: &str) {
    let path = parity_file(name);
    if capturing() {
        std::fs::create_dir_all(path.parent().expect("snapshot parent")).expect("snapshot dir");
        std::fs::write(&path, actual).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
        return;
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "read {}: {e}; run scripts/parity.sh capture",
            path.display()
        )
    });
    assert_eq!(
        actual,
        expected,
        "the text surface drifted from {}; run scripts/parity.sh capture and review the diff",
        path.display()
    );
}

/// Visible command paths, one per line, root first, children sorted by name.
/// Hidden child processes are not part of the user surface.
fn push_paths(cmd: &clap::Command, path: &str, out: &mut Vec<String>) {
    out.push(path.to_string());
    let mut children: Vec<_> = cmd
        .get_subcommands()
        .filter(|sub| !sub.is_hide_set())
        .collect();
    children.sort_by_key(|sub| sub.get_name().to_string());
    for sub in children {
        push_paths(sub, &format!("{path} {}", sub.get_name()), out);
    }
}

fn command_paths() -> String {
    let mut paths = Vec::new();
    push_paths(&Cli::command(), "nile", &mut paths);
    paths.join("\n") + "\n"
}

/// `:help` plus the two usage strings a bad `:cmd` line prints.
#[cfg(feature = "tui")]
fn cmd_help() -> String {
    format!(
        "########## :help ##########\n{}\n\
         ########## :effect usage ##########\n{}\n\
         ########## :track usage ##########\n{}\n",
        crate::tui::COMMAND_HELP,
        nle_core::action::EFFECT_USAGE,
        nle_core::action::TRACK_USAGE,
    )
}

#[test]
fn the_visible_command_tree_matches_the_snapshot() {
    compare_or_capture(&command_paths(), paths_name());
}

#[cfg(feature = "tui")]
#[test]
fn the_cmd_help_matches_the_snapshot() {
    compare_or_capture(&cmd_help(), "cmd-help.txt");
}
