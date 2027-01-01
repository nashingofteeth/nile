//! Guard the bundled operator skill (`skill/nile/`): every `nile <verb>` in
//! code spans/blocks is a real visible subcommand, and every referenced
//! `references/*.md` file is bundled by `cmd::skill::FILES`.

use super::*;

use std::collections::BTreeSet;

use clap::CommandFactory as _;

const TUI_GATED: &[&str] = &["edit"];

/// Code fences and inline code spans: prose words after "nile" are not
/// commands, so only code regions are scanned.
fn code_regions(text: &str) -> Vec<&str> {
    let mut regions = Vec::new();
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
    regions
}

/// The command word after each `nile ` in a code region.
fn nile_commands(region: &str) -> Vec<(&str, String)> {
    let mut out = Vec::new();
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
                out.push((after, verb));
            }
        }
        rest = &rest[at + 5..];
    }
    out
}

/// Every `nile <verb>` whose verb starts lowercase in code fences and inline
/// code spans.
fn documented_verbs(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for region in code_regions(text) {
        for (_, verb) in nile_commands(region) {
            out.insert(verb);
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
fn skill_documented_subcommands_are_real() {
    let root = Cli::command();
    for (name, body) in crate::cmd::skill::FILES {
        for region in code_regions(body) {
            for (after, verb) in nile_commands(region) {
                let Some(cmd) = root.get_subcommands().find(|sub| sub.get_name() == verb) else {
                    continue;
                };
                if cmd.get_subcommands().next().is_none() {
                    if matches!(verb.as_str(), "effect" | "transition") {
                        check_positional_kind(name, &verb, after[verb.len()..].trim_start());
                    }
                    continue;
                }
                let rest = after[verb.len()..].trim_start();
                let sub: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')
                    .collect();
                if sub.is_empty() {
                    continue;
                }
                let known = cmd.get_subcommands().any(|child| {
                    child.get_name() == sub || child.get_all_aliases().any(|alias| alias == sub)
                });
                assert!(
                    known,
                    "{name}: `nile {verb} {sub}` names no subcommand of `{verb}`"
                );
            }
        }
    }
}

/// Positional-kind verbs (`effect crop`, `transition dissolve`) have no clap
/// subcommands, so validate their kind through the same `:cmd` parser the
/// CLI uses: a removed or invented kind must fail this guard.
fn check_positional_kind(name: &str, verb: &str, rest: &str) {
    if rest.starts_with('-') {
        return;
    }
    let token: String = rest
        .chars()
        .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')
        .collect();
    if token.is_empty() {
        return;
    }
    let defaults = nle_core::action::ParseDefaults::default();
    let parse = |extra: &[&str]| {
        let mut args = vec![token.clone(), "--clip".to_string(), "1".to_string()];
        if verb == "transition" {
            args = vec![token.clone(), "--at".to_string(), "1".to_string()];
        }
        args.extend(extra.iter().map(|s| (*s).to_string()));
        nle_core::action::parse_tokens(verb, args, &defaults).is_ok()
    };
    let valid = match verb {
        "effect" => parse(&[]) || parse(&["--path", "mask.png"]),
        "transition" => parse(&[]),
        _ => true,
    };
    assert!(
        valid,
        "{name}: `nile {verb} {token}` is not a valid {verb} kind"
    );
}

#[test]
fn skill_help_guidance_uses_valid_clap_form() {
    for (name, body) in crate::cmd::skill::FILES {
        assert!(
            !body.contains("nile --help "),
            "{name}: `nile --help <verb>` prints root help; use `nile <verb> --help`"
        );
        assert!(
            !body.contains("--help <verb>"),
            "{name}: `--help <verb>` is not a clap spelling; use `nile <verb> --help`"
        );
    }
}

#[test]
fn skill_effect_keying_is_one_key_per_call() {
    for (name, body) in crate::cmd::skill::FILES {
        assert!(
            !body.contains("repeated `--at"),
            "{name}: effect keying takes one --at per invocation, not a repeated flag"
        );
        for region in code_regions(body) {
            for line in region.lines() {
                let command = line.split('#').next().unwrap_or("");
                if command.contains("nile ") && command.matches("--at").count() > 1 {
                    panic!("{name}: one command line repeats --at: {line}");
                }
            }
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
        let stop = after.find(['`', ')', ' ', '\n']).unwrap_or(after.len());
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
