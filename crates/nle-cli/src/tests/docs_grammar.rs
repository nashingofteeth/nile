//! Guard `docs/cli.md` and the README command paragraph against CLI drift.
//!
//! The command reference is hand-written; this test reads it hermetically and
//! compares the verbs it names with `Cli::command()`. The README paragraph is
//! the one place where `:` spellings and CLI spellings differ, so both sides
//! are checked against the real subcommands (and `COMMAND_HELP` for the
//! TUI-only list).

use std::collections::BTreeSet;

use clap::CommandFactory as _;

use super::*;

/// Verbs behind the default `tui` feature; a headless build does not define
/// them, so a doc mention is skipped rather than failed.
const TUI_GATED: &[&str] = &["edit"];

/// The verb after a `nile ` token, when it starts a command word.
fn verb_at(line: &str, at: usize) -> Option<String> {
    let before = line[..at].chars().next_back();
    if before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '-') {
        return None;
    }
    let after = &line[at + 5..];
    let verb: String = after
        .chars()
        .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')
        .collect();
    verb.chars()
        .next()
        .is_some_and(|c| c.is_ascii_lowercase())
        .then_some(verb)
}

/// `nile <verb>` occurrences inside fenced blocks, with 1-based line numbers.
/// A `#` line is a shell comment, not a command.
fn fenced_nile_verbs(text: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut fence = false;
    for (index, line) in text.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            fence = !fence;
            continue;
        }
        if !fence || line.trim_start().starts_with('#') {
            continue;
        }
        let mut rest = line;
        let mut base = 0;
        while let Some(at) = rest.find("nile ") {
            let absolute = base + at;
            if let Some(verb) = verb_at(line, absolute) {
                out.push((index + 1, verb));
            }
            let step = at + 5;
            rest = &rest[step..];
            base += step;
        }
    }
    out
}

/// Every `nile <verb>` token anywhere in `text` (fenced or prose), for the
/// reverse check. Whole words only: `nile import-edl` is not `nile import`.
fn documented_verbs(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for line in text.lines() {
        let mut rest = line;
        let mut base = 0;
        while let Some(at) = rest.find("nile ") {
            let absolute = base + at;
            if let Some(verb) = verb_at(line, absolute) {
                out.insert(verb);
            }
            let step = at + 5;
            rest = &rest[step..];
            base += step;
        }
    }
    out
}

fn real_verbs() -> (BTreeSet<String>, BTreeSet<String>) {
    let root = Cli::command();
    let mut visible = BTreeSet::new();
    let mut all = BTreeSet::new();
    for sub in root.get_subcommands() {
        let name = sub.get_name().to_string();
        all.insert(name.clone());
        if name != "help" && !sub.is_hide_set() {
            visible.insert(name);
        }
    }
    (visible, all)
}

fn skipped(verb: &str) -> bool {
    !cfg!(feature = "tui") && TUI_GATED.contains(&verb)
}

/// Every `nile <verb>` in fenced blocks must be a real, visible subcommand.
/// Returns the number of distinct verbs checked.
fn check_fenced(text: &str, file: &str) -> Result<usize, String> {
    let (visible, _) = real_verbs();
    let mut checked = BTreeSet::new();
    for (line, verb) in fenced_nile_verbs(text) {
        if skipped(&verb) {
            continue;
        }
        if !visible.contains(&verb) {
            return Err(format!(
                "{file}:{line}: `nile {verb}` is not a subcommand of Cli"
            ));
        }
        checked.insert(verb);
    }
    Ok(checked.len())
}

/// The README text from "Most verbs are" through the `:help` sentence.
fn readme_paragraph(text: &str) -> &str {
    let start = text
        .find("Most verbs are")
        .expect("README command paragraph");
    let tail = &text[start..];
    let end = tail
        .find("prints the whole list")
        .map(|at| at + "prints the whole list".len())
        .expect("README :help sentence");
    &tail[..end]
}

/// `:verb` pairs that name their CLI spelling as `(nile verb)`.
fn readme_pairs(paragraph: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = paragraph;
    while let Some(at) = rest.find(':') {
        let after = &rest[at + 1..];
        let name: String = after
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect();
        if name.is_empty() {
            rest = &after[1..];
            continue;
        }
        let tail = &after[name.len()..];
        if let Some(at) = tail.find("(`nile ")
            && at < 40
        {
            let verb: String = tail[at + 7..]
                .chars()
                .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')
                .collect();
            if !verb.is_empty() {
                out.push((name, verb));
            }
        }
        rest = tail;
    }
    out
}

/// The verbs the README calls TUI-only (the list before `; :help`).
#[cfg(feature = "tui")]
fn readme_tui_only(paragraph: &str) -> BTreeSet<String> {
    let start = paragraph
        .find("TUI-only commands:")
        .expect("README TUI-only list")
        + "TUI-only commands:".len();
    let tail = &paragraph[start..];
    let list = tail.split(';').next().unwrap_or(tail);
    let mut out = BTreeSet::new();
    let mut rest = list;
    while let Some(at) = rest.find(':') {
        let after = &rest[at + 1..];
        let name: String = after
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect();
        if name.is_empty() {
            rest = &after[1..];
            continue;
        }
        out.insert(name.clone());
        rest = &after[name.len()..];
    }
    out
}

/// The TUI command names, including the `trim-in|out` shorthand.
#[cfg(feature = "tui")]
fn command_help_verbs() -> BTreeSet<String> {
    let list = crate::tui::COMMAND_HELP
        .strip_prefix("commands — ")
        .unwrap_or(crate::tui::COMMAND_HELP);
    let mut out = BTreeSet::new();
    for entry in list.split(" · ") {
        let entry = entry.trim();
        let entry = entry.strip_prefix(':').unwrap_or(entry);
        let mut parts = entry.split('|');
        let first = parts.next().unwrap_or(entry);
        out.insert(first.to_string());
        if let Some((prefix, _)) = first.rsplit_once('-') {
            for part in parts {
                out.insert(format!("{prefix}-{part}"));
            }
        } else {
            for part in parts {
                out.insert(part.to_string());
            }
        }
    }
    out
}

#[test]
fn docs_cli_fenced_commands_are_real_subcommands() {
    let docs = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/cli.md"));
    let checked = check_fenced(docs, "docs/cli.md").expect("docs/cli.md");
    assert!(
        checked > 10,
        "the scanner found only {checked} distinct verbs"
    );
}

#[test]
fn a_mutated_docs_copy_names_the_bogus_verb_and_line() {
    let docs = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/cli.md"));
    let mutated = format!("{docs}\n```\nnile bogus-verb\n```\n");
    let line = mutated
        .lines()
        .position(|line| line.contains("bogus-verb"))
        .expect("mutated line")
        + 1;
    let error = check_fenced(&mutated, "docs/cli.md").expect_err("bogus verb");
    assert!(error.contains("bogus-verb"), "{error}");
    assert!(
        error.contains(&format!("docs/cli.md:{line}:")),
        "{error} (expected line {line})"
    );
}

#[test]
fn comments_and_words_around_nile_are_ignored() {
    let text = "```\n# nile detects cuts\nthis keeps a juvenile project\nnile split --at 1\n```\n";
    assert_eq!(fenced_nile_verbs(text), vec![(4, "split".into())]);
}

#[test]
fn the_reverse_check_requires_a_whole_word() {
    let only = "```\nnile import-edl show.edl\nnile trim-in --at 1\n```\n";
    let verbs = documented_verbs(only);
    assert!(!verbs.contains("import"), "{verbs:?}");
    assert!(!verbs.contains("trim"), "{verbs:?}");
    assert!(verbs.contains("import-edl"), "{verbs:?}");
}

#[test]
fn every_visible_subcommand_is_documented() {
    let docs = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/cli.md"));
    let (visible, _) = real_verbs();
    let documented = documented_verbs(docs);
    let missing: Vec<&String> = visible.difference(&documented).collect();
    assert!(missing.is_empty(), "undocumented subcommands: {missing:?}");
}

#[test]
fn the_readme_paragraph_matches_the_cli_and_tui() {
    let readme = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../README.md"));
    let paragraph = readme_paragraph(readme);
    let (_, all) = real_verbs();
    let pairs = readme_pairs(paragraph);
    let expected = [
        ("detect", "detect-edits"),
        ("edl-import", "import-edl"),
        ("otio-import", "import-otio"),
        ("purge", "purge-stumps"),
        ("hist", "history"),
        ("seq", "sequence"),
        ("jobs", "job"),
    ];
    for (colon, verb) in expected {
        assert!(
            pairs
                .iter()
                .any(|(name, target)| name == colon && target == verb),
            "README pair `:{colon}` -> `nile {verb}` missing; found {pairs:?}"
        );
    }
    for (colon, verb) in &pairs {
        if skipped(verb) {
            continue;
        }
        assert!(
            all.contains(verb),
            "README names `:{colon}` as `nile {verb}`, which is not a subcommand"
        );
    }

    #[cfg(feature = "tui")]
    {
        let help = command_help_verbs();
        let tui_only = readme_tui_only(paragraph);
        assert!(!tui_only.is_empty(), "no TUI-only verbs in the README list");
        for name in &tui_only {
            assert!(
                help.contains(name),
                "README calls `:{name}` TUI-only, but COMMAND_HELP does not list it"
            );
        }
        // Reverse: a TUI command that is neither a CLI verb nor a README pair
        // target must appear in the README's TUI-only list.
        let pair_colons: BTreeSet<String> = pairs.iter().map(|(colon, _)| colon.clone()).collect();
        let non_cli: BTreeSet<String> = help
            .difference(&all)
            .filter(|name| !pair_colons.contains(*name))
            .cloned()
            .collect();
        assert_eq!(non_cli, tui_only, "TUI-only list drift");
    }
}

#[test]
#[cfg(feature = "tui")]
fn every_parse_verb_is_listed_in_command_help() {
    // Internal pure-model spelling (hidden in clap too), so `:help` omits it.
    const HIDDEN_PARSE_VERBS: &[&str] = &["add-linked"];

    /// Each `parse_verb` match arm's string spellings. Only the first is the
    /// canonical command name; the rest are accepted aliases.
    fn parse_verb_clauses() -> Vec<Vec<String>> {
        let src = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../nle-core/src/action/parse/mod.rs"
        ));
        let body = src
            .split_once("fn parse_verb(")
            .expect("parse_verb in action/parse/mod.rs")
            .1;
        let arms = body
            .split_once("other =>")
            .expect("parse_verb fallback arm")
            .0;
        let mut clauses = Vec::new();
        for line in arms.lines() {
            let line = line.trim_start();
            let Some((lhs, _)) = line.split_once("=>") else {
                continue;
            };
            if !lhs.trim_start().starts_with('"') {
                continue;
            }
            let mut names = Vec::new();
            let mut rest = lhs;
            while let Some(open) = rest.find('"') {
                let after = &rest[open + 1..];
                let Some(close) = after.find('"') else {
                    break;
                };
                names.push(after[..close].to_string());
                rest = &after[close + 1..];
            }
            assert!(!names.is_empty(), "unparsed parse_verb arm: {line:?}");
            clauses.push(names);
        }
        clauses
    }

    let clauses = parse_verb_clauses();
    let verbs: BTreeSet<String> = clauses.iter().map(|names| names[0].clone()).collect();
    assert!(verbs.len() > 20, "parse_verb scan found only {verbs:?}");
    assert!(
        verbs.contains("link") && verbs.contains("unlink"),
        "parse_verb scan missed link/unlink: {verbs:?}"
    );
    let help = command_help_verbs();
    for verb in &verbs {
        if HIDDEN_PARSE_VERBS.contains(&verb.as_str()) {
            assert!(
                !help.contains(verb),
                "hidden parse verb :{verb} is listed in COMMAND_HELP"
            );
        } else {
            assert!(help.contains(verb), "COMMAND_HELP is missing :{verb}");
        }
    }
    for hidden in HIDDEN_PARSE_VERBS {
        assert!(
            verbs.contains(*hidden),
            "HIDDEN_PARSE_VERBS names `{hidden}`, which parse_verb does not accept"
        );
        if let Some(sub) = Cli::command()
            .get_subcommands()
            .find(|sub| sub.get_name() == *hidden)
        {
            assert!(
                sub.is_hide_set(),
                "hidden parse verb `:{hidden}` is visible in clap; list it in COMMAND_HELP"
            );
        }
    }
    for clause in &clauses {
        for alias in &clause[1..] {
            assert!(
                !help.contains(alias),
                "COMMAND_HELP lists alias :{alias} instead of canonical :{}",
                clause[0]
            );
        }
    }
}

#[test]
#[cfg(feature = "tui")]
fn command_help_entries_parse_the_shorthand() {
    let help = command_help_verbs();
    assert!(help.contains("trim-in"), "{help:?}");
    assert!(help.contains("trim-out"), "{help:?}");
    assert!(!help.contains("trim-in|out"), "{help:?}");
}
