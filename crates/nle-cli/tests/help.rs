//! The real process must print the same top-level help the clap tree renders
//! into `scripts/parity/cli-help.txt`. The recursive unit snapshot proves the
//! whole tree; this proves the binary's `--help` path agrees with it.
//!
//! Default features only: the headless binary has a smaller command tree, and
//! its action flags are pinned by `tests/grammar/flags.rs` in both builds.

#![cfg(feature = "tui")]

use std::process::Command;

const SNAPSHOT: &str = include_str!("../../../scripts/parity/cli-help.txt");

fn section<'a>(text: &'a str, path: &str) -> &'a str {
    let marker = format!("########## {path} ##########\n");
    let start = text
        .find(&marker)
        .unwrap_or_else(|| panic!("{path} is missing from the CLI help snapshot"))
        + marker.len();
    let rest = &text[start..];
    let end = rest.find("\n########## ").unwrap_or(rest.len());
    &rest[..end]
}

#[test]
fn the_binary_help_matches_the_rendered_tree() {
    let out = Command::new(env!("CARGO_BIN_EXE_nile"))
        .arg("--help")
        .output()
        .expect("run nile --help");
    assert!(
        out.status.success(),
        "nile --help failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let actual = String::from_utf8(out.stdout).expect("help is UTF-8");
    assert_eq!(
        actual.trim_end(),
        section(SNAPSHOT, "nile").trim_end(),
        "the binary's --help drifted from the clap tree snapshot"
    );
}
