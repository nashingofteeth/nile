//! Guard the bundled operator skill (`skill/nile/`): every `nile <verb>` in
//! code spans/blocks is a real visible subcommand, and every referenced
//! `references/*.md` file is bundled by `cmd::skill::FILES`.

use super::*;

use std::collections::BTreeSet;

use clap::CommandFactory as _;

const TUI_GATED: &[&str] = &["edit"];

/// Every `nile <verb>` whose verb starts lowercase in code fences and inline
/// code spans. Prose words after "nile" are not commands, so only code regions
/// are scanned.
fn documented_verbs(text: &str) -> BTreeSet<String> {
    let mut regions: Vec<&str> = Vec::new();
    let mut fenced = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            regions.push(line);
        } else {
            let mut rest = line;
            while let Some(at) = rest.find('`') {
                let after = &rest[at + 1..];
                if let Some(end) = after.find('`') {
                    regions.push(&after[..end]);
                    rest = &after[end + 1..];
                } else {
                    break;
                }
            }
        }
    }
    let mut out = BTreeSet::new();
    for region in regions {
        let mut rest = region;
        while let Some(at) = rest.find("nile ") {
            let before = rest[..at].chars().next_back();
            if !before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '-') {
                let after = &rest[at + 5..];
                let verb: String = after
                    .chars()
                    .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')
                    .collect();
                if verb.chars().next().is_some_and(|c| c.is_ascii_lowercase()) {
                    out.insert(verb);
                }
            }
            rest = &rest[at + 5..];
        }
    }
    out
}

fn visible_verbs() -> BTreeSet<String> {
    let root = Cli::command();
    let mut out = BTreeSet::new();
    for sub in root.get_subcommands() {
        let name = sub.get_name().to_string();
        if name != "help" && !sub.is_hide_set() {
            out.insert(name);
        }
    }
    out
}

#[test]
fn skill_commands_are_real_subcommands() {
    let visible = visible_verbs();
    for (name, body) in crate::cmd::skill::FILES {
        let verbs = documented_verbs(body);
        assert!(!verbs.is_empty(), "{name}: no commands found");
        for verb in verbs {
            if !cfg!(feature = "tui") && TUI_GATED.contains(&verb.as_str()) {
                continue;
            }
            assert!(
                visible.contains(&verb),
                "{name}: `nile {verb}` is not a visible subcommand"
            );
        }
    }
}

#[test]
fn skill_references_are_bundled() {
    let (_, skill) = crate::cmd::skill::FILES[0];
    let bundled: BTreeSet<&str> = crate::cmd::skill::FILES
        .iter()
        .map(|(name, _)| *name)
        .collect();
    let mut rest = skill;
    let mut seen = 0;
    while let Some(at) = rest.find("references/") {
        let after = &rest[at..];
        let stop = after
            .find(|c: char| c == '`' || c == ')' || c == ' ' || c == '\n')
            .unwrap_or(after.len());
        let path = &after[..stop];
        assert!(
            bundled.contains(path),
            "SKILL.md references {path}, which is not bundled"
        );
        seen += 1;
        rest = &after[stop..];
    }
    assert!(seen >= 3, "expected the three reference links, saw {seen}");
}
