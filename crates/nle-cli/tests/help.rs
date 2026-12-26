//! Runs the real binary for every path in `scripts/parity/cli-paths*.txt` and
//! snapshots exactly what `nile <path> --help` prints. This is the user-facing
//! text, including clap's long form for subcommands and the `nile <path>`
//! usage line; the unit test only enumerates the paths.
//!
//! Two feature-keyed sets exist because the headless binary has a smaller
//! tree. Capture needs both env markers so a stray `UPDATE_PARITY` cannot
//! rewrite the goldens during the gate.

use std::path::{Path, PathBuf};
use std::process::Command;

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

fn help_name() -> &'static str {
    if cfg!(feature = "tui") {
        "cli-help.txt"
    } else {
        "cli-help-headless.txt"
    }
}

fn parity_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/parity")
}

fn read(name: &str) -> String {
    let path = parity_dir().join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "read {}: {e}; run scripts/parity.sh capture",
            path.display()
        )
    })
}

/// The binary's help pads lines with trailing spaces; drop them so
/// `git diff --check` stays clean and the snapshot diff is meaningful.
fn normalize(text: &str) -> String {
    text.lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The first differing line, with the section it belongs to.
fn first_diff(actual: &str, expected: &str) -> String {
    let mut section = String::from("before the first section");
    for (i, (a, b)) in actual.lines().zip(expected.lines()).enumerate() {
        if let Some(path) = a
            .strip_prefix("########## ")
            .and_then(|rest| rest.strip_suffix(" ##########"))
        {
            section = path.to_string();
        }
        if a != b {
            return format!(
                "line {} in `{section}`:\n  actual:   {a:?}\n  expected: {b:?}",
                i + 1
            );
        }
    }
    format!(
        "line {}: one side ended early",
        actual.lines().count().max(expected.lines().count())
    )
}

#[test]
fn every_visible_command_help_matches_the_snapshot() {
    let paths = read(paths_name());
    let mut actual = String::new();
    for line in paths.lines().filter(|line| !line.trim().is_empty()) {
        let path = line.trim();
        let mut args: Vec<&str> = path.split_whitespace().skip(1).collect();
        args.push("--help");
        let out = Command::new(env!("CARGO_BIN_EXE_nile"))
            .args(&args)
            .output()
            .unwrap_or_else(|e| panic!("run `{path} --help`: {e}"));
        assert!(
            out.status.success(),
            "`{path} --help` failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let text = String::from_utf8(out.stdout).expect("help output is UTF-8");
        let text = normalize(&text);
        actual.push_str(&format!("########## {path} ##########\n{text}\n"));
    }

    let target = parity_dir().join(help_name());
    if capturing() {
        std::fs::create_dir_all(target.parent().expect("snapshot parent")).expect("snapshot dir");
        std::fs::write(&target, &actual)
            .unwrap_or_else(|e| panic!("write {}: {e}", target.display()));
        return;
    }
    let expected = read(help_name());
    if actual != expected {
        panic!(
            "help drifted from {} at {}\nrun scripts/parity.sh capture and review the diff",
            target.display(),
            first_diff(&actual, &expected)
        );
    }
}

#[test]
fn migrate_help_names_the_current_migration_target() {
    let out = Command::new(env!("CARGO_BIN_EXE_nile"))
        .args(["project", "migrate", "--help"])
        .output()
        .expect("run project migrate --help");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).expect("help output is UTF-8");
    assert!(text.contains("v33 project to v34"), "{text}");
    assert!(!text.contains("to v32"), "{text}");
}
