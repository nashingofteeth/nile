//! Golden snapshots of the text surface: the recursive clap `--help` tree and
//! the TUI's `:help`/usage text. `scripts/parity.sh capture` rewrites them;
//! `check` (and ordinary `cargo test`) compares.
//!
//! The snapshot is read at runtime, not `include_str!`, so `capture` can write
//! the file in the same invocation and the next run reads it without a
//! recompile. A missing file is a clear failure, not a compile error.

use super::*;

use std::path::Path;
use std::path::PathBuf;

use clap::CommandFactory as _;

/// One block per command path, with a marker no help text contains.
fn push_tree(cmd: &clap::Command, path: &str, out: &mut String) {
    let mut cmd = cmd.clone().color(clap::ColorChoice::Never);
    let help = cmd.render_help().to_string();
    out.push_str(&format!("########## {path} ##########\n{help}\n"));

    // Declaration order is stable, but sorting makes the file insensitive to
    // enum reordering. Hidden child processes are not part of the user
    // surface, so leave them out; `flags.rs` still pins their edit flags.
    let mut children: Vec<_> = cmd
        .get_subcommands()
        .filter(|sub| !sub.is_hide_set())
        .collect();
    children.sort_by_key(|sub| sub.get_name().to_string());
    for sub in children {
        push_tree(sub, &format!("{path} {}", sub.get_name()), out);
    }
}

fn cli_help() -> String {
    let mut out = String::new();
    push_tree(&Cli::command(), "nile", &mut out);
    out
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

fn parity_file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/parity")
        .join(name)
}

fn compare_or_capture(actual: &str, name: &str) {
    let path = parity_file(name);
    if std::env::var_os("UPDATE_PARITY").is_some() {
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

#[test]
fn the_cli_help_tree_matches_the_snapshot() {
    compare_or_capture(&cli_help(), "cli-help.txt");
}

#[cfg(feature = "tui")]
#[test]
fn the_cmd_help_matches_the_snapshot() {
    compare_or_capture(&cmd_help(), "cmd-help.txt");
}
