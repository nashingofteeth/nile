use super::*;

/// Every clap option on an action verb must be pinned for *that verb* by a
/// table, a valid argv, or a bool cross-parse. Without this, a flag added to
/// clap alone is accepted there and refused by `:cmd` (or silently means
/// something else); a bare-name check would also accept `--frames` on `split`
/// just because `gap` uses it. Bools get an extra check: the parser tables are
/// global, so declaring one on the wrong verb must fail a real `:cmd` parse.
/// The verb policy is explicit: catalog action verbs are listed, every
/// process/query/server verb is allowlisted with its reason, and an unknown
/// clap verb fails the test instead of being inferred from a parser error.
#[test]
fn every_action_verb_flag_is_pinned_on_its_own_verb() {
    use clap::CommandFactory as _;
    use std::collections::{BTreeMap, BTreeSet};

    // Clap's top-level verbs whose command is a catalog Action (`remove` is
    // the CLI spelling of `:delete`).
    const ACTION_VERBS: &[&str] = &[
        "trim-in",
        "trim-out",
        "split",
        "split-all",
        "gap",
        "delete",
        "yank",
        "paste",
        "extend",
        "remove",
        "speed",
        "purge-stumps",
        "transition",
        "effect",
        "undo",
        "redo",
        "media",
        "track",
        "annotation",
        "text",
        "adjustment",
        "replace-range",
        "link",
        "unlink",
        "add-linked",
    ];

    // Everything else: no catalog Action, so there is no `:cmd` spelling for
    // its flags to drift from. Nested read-only commands are listed by path.
    const NON_ACTION: &[(&str, &str)] = &[
        ("default", "set/show the project default"),
        ("init", "build a project from scratch"),
        ("project", "project-file migration"),
        ("import", "probe and write the media pool"),
        ("add", "probe + import + Paste in one process step"),
        ("show", "read-only timeline print"),
        ("history", "read-only undo log"),
        ("seek", "session playhead write"),
        ("group", "media-group query/maintenance"),
        ("analysis", "analysis products and ML sidecars"),
        ("intent", "expert proposal review"),
        ("transcribe", "Python ASR/diarization sidecars"),
        ("transcript", "stored-transcript text editing"),
        ("frames", "ffmpeg stills"),
        ("sheet", "ffmpeg contact sheet"),
        ("still", "ffmpeg one composite frame image"),
        ("report", "read-only render report"),
        ("sequence", "sequence metadata/session commands"),
        ("cache", "on-disk cache maintenance"),
        ("import-edl", "rebuild a project from an EDL"),
        ("import-atem", "rebuild a project from a switcher log"),
        ("import-otio", "rebuild a project from OTIO"),
        (
            "export-otio",
            "write a Resolve-compatible OTIO timeline export",
        ),
        ("state-path", "internal path print"),
        ("analysis-analyzer", "hidden analyzer child process"),
        ("kitty-relay", "internal kitty image relay child process"),
        ("detect-edits", "ffmpeg analysis + project rebuild"),
        ("bench", "export benchmark"),
        ("export", "render process"),
        ("job", "server-owned render jobs"),
        ("edit", "interactive TUI session"),
        ("edl", "read-only composite print"),
        ("serve", "JSON-RPC server"),
        ("mcp", "MCP server"),
        ("probe", "ffprobe summary"),
        ("trim", "ffmpeg cut process"),
        // Read-only subcommands under an action verb.
        ("media ls", "read-only pool listing"),
        ("track ls", "read-only track listing"),
        ("annotation ls", "read-only annotation listing"),
        ("annotation check", "render-report check, not an edit"),
        ("action", "protocol batch front door and action catalog"),
        (
            "skill",
            "print/install the bundled host-agent operator skill",
        ),
    ];

    // Root-level global args; clap propagates them into every subcommand.
    const GLOBAL: &[&str] = &["--project", "-p"];

    fn policy(path: &str) -> bool {
        if NON_ACTION.iter().any(|(p, _)| *p == path) {
            return false;
        }
        if path.contains(' ') {
            // Nested under an action verb (`track add`, `annotation rm`, …).
            return true;
        }
        assert!(
            ACTION_VERBS.contains(&path),
            "clap verb {path:?} is neither an action verb nor in NON_ACTION — \
             list it (and say why) before its flags can escape parity"
        );
        true
    }

    fn find_cmd<'a>(root: &'a clap::Command, path: &str) -> Option<&'a clap::Command> {
        let mut cmd = root;
        for name in path.split_whitespace() {
            cmd = cmd.get_subcommands().find(|sub| sub.get_name() == name)?;
        }
        Some(cmd)
    }

    let root = Cli::command();

    // The policy is a list, not a guess: every clap verb is classified up
    // front, and every listed action verb and allowlist entry must exist.
    let root_names: Vec<String> = root
        .get_subcommands()
        .map(|sub| sub.get_name().to_string())
        .collect();
    for name in &root_names {
        policy(name);
    }
    for verb in ACTION_VERBS {
        assert!(
            root_names.iter().any(|name| name == verb),
            "ACTION_VERBS names {verb:?}, which clap does not define"
        );
    }
    for (path, _) in NON_ACTION {
        // `edit` exists only with the default `tui` feature.
        if *path == "edit" && !cfg!(feature = "tui") {
            continue;
        }
        assert!(
            find_cmd(&root, path).is_some(),
            "NON_ACTION lists {path:?}, which clap no longer defines — \
             drop or rename the allowlist entry"
        );
    }

    // Resolve an argv to the clap verb path it addresses: leading tokens that
    // name subcommands descend, and a positional (`effect` kind, `speed`
    // percentage) stops the walk.
    fn verb_path(root: &clap::Command, argv: &[&str]) -> String {
        let mut cmd = root;
        let mut path = Vec::new();
        for tok in argv {
            let Some(sub) = cmd.get_subcommands().find(|sub| sub.get_name() == *tok) else {
                break;
            };
            path.push(sub.get_name().to_string());
            cmd = sub;
        }
        path.join(" ")
    }

    fn pin_argv(root: &clap::Command, argv: &[&str], pinned: &mut BTreeSet<(String, String)>) {
        let verb = verb_path(root, argv);
        for tok in argv {
            if let Some(long) = tok.strip_prefix("--") {
                let name = long.split('=').next().unwrap_or(long);
                if !name.is_empty() {
                    pinned.insert((verb.clone(), format!("--{name}")));
                }
            } else if let Some(short) = tok.strip_prefix('-')
                && !short.is_empty()
                && !short.starts_with('-')
                && !short.chars().next().is_some_and(|c| c.is_ascii_digit())
            {
                pinned.insert((verb.clone(), format!("-{short}")));
            }
        }
    }

    const SPEED_CASE: &[&str] = &["speed", "1", "200", "--track", "2"];
    const REMOVE_CASE: &[&str] = &["remove", "1", "--ripple"];

    let mut pinned: BTreeSet<(String, String)> = BTreeSet::new();
    let mut cases_by_verb: BTreeMap<String, Vec<&[&str]>> = BTreeMap::new();
    for argv in PARITY_CASES
        .iter()
        .chain(EXTRA_CASES)
        .chain(super::TEXT_CASES)
        .chain(super::JSON_CASES)
        .chain(super::JSON_EXTRA_CASES)
    {
        pin_argv(&root, argv, &mut pinned);
        cases_by_verb
            .entry(verb_path(&root, argv))
            .or_default()
            .push(*argv);
    }
    // The two CLI-shaped spellings are cross-parsed separately in the sweep.
    for argv in [SPEED_CASE, REMOVE_CASE] {
        pin_argv(&root, argv, &mut pinned);
        cases_by_verb
            .entry(verb_path(&root, argv))
            .or_default()
            .push(argv);
    }

    fn is_declared_bool(arg: &clap::Arg) -> bool {
        let Some(long) = arg.get_long() else {
            return false;
        };
        (matches!(arg.get_action(), clap::ArgAction::SetTrue)
            && nle_core::action::BOOL_FLAGS.contains(&long))
            || (matches!(arg.get_action(), clap::ArgAction::Set)
                && nle_core::action::OPTIONAL_BOOL_FLAGS.contains(&long))
    }

    fn declared_bools(sub: &clap::Command) -> Vec<String> {
        sub.get_arguments()
            .filter(|arg| is_declared_bool(arg))
            .filter_map(|arg| arg.get_long().map(str::to_string))
            .collect()
    }

    // The CLI-only spellings whose `:cmd` line differs. Bools only appear on
    // `remove` today (its clip id is positional, `:delete` takes `--clip`).
    fn colon_line(argv: &[&str]) -> String {
        if argv.first() == Some(&"remove") {
            format!("delete --clip {}", argv[1..].join(" "))
        } else {
            argv.join(" ")
        }
    }

    // A globally-known bool still has to mean the same thing on *this* verb.
    // Seed the line with an existing valid case that spells the bool, or the
    // shortest case for the verb plus the flag, then require Ok/Ok equality.
    // No Err/Err exemption is needed: every action verb has a valid seed.
    let defaults = nle_core::ParseDefaults::default();
    let mut bool_failures = Vec::new();

    #[allow(clippy::too_many_arguments)]
    fn check_bools(
        cmd: &clap::Command,
        path: &str,
        cases: &BTreeMap<String, Vec<&[&str]>>,
        defaults: &nle_core::ParseDefaults,
        pinned: &mut BTreeSet<(String, String)>,
        failures: &mut Vec<String>,
    ) {
        for sub in cmd.get_subcommands() {
            let sub_path = if path.is_empty() {
                sub.get_name().to_string()
            } else {
                format!("{path} {}", sub.get_name())
            };
            if !policy(&sub_path) {
                continue;
            }
            for flag in declared_bools(sub) {
                let spelled = format!("--{flag}");
                let inline = format!("{spelled}=");
                let Some(seed) = cases.get(&sub_path).and_then(|list| {
                    list.iter()
                        .find(|argv| {
                            argv.iter()
                                .any(|tok| *tok == spelled || tok.starts_with(&inline))
                        })
                        .or_else(|| list.iter().min_by_key(|argv| argv.len()))
                        .copied()
                }) else {
                    failures.push(format!("{spelled} ({sub_path}): no parity case to seed it"));
                    continue;
                };
                let mut argv: Vec<String> = seed.iter().map(|tok| (*tok).to_string()).collect();
                if !argv
                    .iter()
                    .any(|tok| tok == &spelled || tok.starts_with(&inline))
                {
                    argv.push(spelled.clone());
                }
                let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
                let mut full: Vec<std::ffi::OsString> = vec![std::ffi::OsString::from("nile")];
                full.extend(refs.iter().map(std::ffi::OsString::from));
                let action = match Cli::try_parse_from(full.clone()) {
                    Ok(cli) => match catalog_action(&cli, &full) {
                        Ok(action) => action,
                        Err(e) => {
                            failures
                                .push(format!("{spelled} ({sub_path}): clap action refuses {e}"));
                            continue;
                        }
                    },
                    Err(e) => {
                        failures.push(format!("{spelled} ({sub_path}): clap refuses {e}"));
                        continue;
                    }
                };
                match nle_core::action::parse(&colon_line(&refs), defaults) {
                    Ok(catalog) if catalog == action => {
                        pinned.insert((sub_path.clone(), spelled));
                    }
                    Ok(catalog) => failures.push(format!(
                        "{spelled} ({sub_path}): clap {action:?} != :cmd {catalog:?}"
                    )),
                    Err(e) => failures.push(format!(
                        "{spelled} ({sub_path}): :cmd refuses {e} (clap accepted {action:?})"
                    )),
                }
            }
            check_bools(sub, &sub_path, cases, defaults, pinned, failures);
        }
    }

    check_bools(
        &root,
        "",
        &cases_by_verb,
        &defaults,
        &mut pinned,
        &mut bool_failures,
    );
    bool_failures.sort();
    bool_failures.dedup();
    assert!(
        bool_failures.is_empty(),
        "clap bools that do not mean the same thing in :cmd: {bool_failures:?}"
    );

    fn collect(
        cmd: &clap::Command,
        path: &str,
        pinned: &mut BTreeSet<(String, String)>,
        uncovered: &mut Vec<String>,
    ) {
        for sub in cmd.get_subcommands() {
            let sub_path = if path.is_empty() {
                sub.get_name().to_string()
            } else {
                format!("{path} {}", sub.get_name())
            };
            if !policy(&sub_path) {
                continue;
            }
            for arg in sub.get_arguments() {
                if matches!(arg.get_id().as_str(), "help" | "version") {
                    continue;
                }
                if let Some(long) = arg.get_long() {
                    let key = (sub_path.clone(), format!("--{long}"));
                    if GLOBAL.contains(&key.1.as_str()) {
                        continue;
                    }
                    // Bools are pinned only by `check_bools` above; a refused
                    // one is reported there rather than double-counted here.
                    if is_declared_bool(arg) {
                        continue;
                    }
                    if !pinned.contains(&key) {
                        uncovered.push(format!("{} ({sub_path})", key.1));
                    }
                }
                if let Some(short) = arg.get_short() {
                    let key = (sub_path.clone(), format!("-{short}"));
                    if GLOBAL.contains(&key.1.as_str()) {
                        continue;
                    }
                    // The global SHORT_FLAGS table proves the tokenizer knows
                    // the spelling; it does not prove a parity case exercised
                    // it on *this* verb. Only a case spelling `-x` pins it.
                    if !pinned.contains(&key) {
                        uncovered.push(format!("{} ({sub_path})", key.1));
                    }
                }
            }
            collect(sub, &sub_path, pinned, uncovered);
        }
    }

    let mut uncovered = Vec::new();
    collect(&root, "", &mut pinned, &mut uncovered);
    uncovered.sort();
    uncovered.dedup();
    assert!(
        uncovered.is_empty(),
        "action-verb flags with no parity case or table on that verb: {uncovered:?}"
    );

    // No dead tokenizer short: each table entry must exist on a clap verb.
    // `-o` is export/trim's output flag — allowlisted process verbs, not
    // catalog actions — but `:export -o` still tokenizes through this table,
    // so "some clap verb" is the right table-direction cross-check; every
    // short on an action verb is still pinned per verb above.
    fn all_shorts(cmd: &clap::Command, out: &mut BTreeSet<String>) {
        for sub in cmd.get_subcommands() {
            for arg in sub.get_arguments() {
                if let Some(short) = arg.get_short() {
                    out.insert(short.to_string());
                }
            }
            all_shorts(sub, out);
        }
    }
    let mut clap_shorts = BTreeSet::new();
    all_shorts(&root, &mut clap_shorts);
    for (short, long) in nle_core::action::SHORT_FLAGS {
        assert!(
            clap_shorts.contains(*short),
            "SHORT_FLAGS has -{short} -> --{long}, but no clap verb declares -{short}"
        );
    }
}

fn parse_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../nle-core/src/action/parse")
}

/// Every Rust source in `action/parse`, read from disk so a new verb module
/// joins the reverse flag scan without a second hand-maintained list.
fn parse_sources() -> Vec<(String, String)> {
    let dir = parse_dir();
    let mut sources = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("read action/parse") {
        let path = entry.expect("parse entry").path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("rs") {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .expect("parser file name")
            .to_string();
        sources.push((
            format!("parse/{name}"),
            std::fs::read_to_string(&path).expect("read parser source"),
        ));
    }
    sources.sort();
    assert!(!sources.is_empty(), "action/parse scan found no sources");
    sources
}

/// The reverse of the footprint test: a flag the shared parser reads must be a
/// flag some clap action verb declares. The parser is procedural, so this
/// scans its sources for the flag literals passed to the readers; a
/// parser-only flag fails here.
#[test]
fn the_shared_parser_reads_only_flags_clap_declares() {
    use clap::CommandFactory as _;
    use std::collections::BTreeSet;

    const READERS: &[&str] = &[
        "take(",
        "take_opt(",
        "take_all(",
        "take_bool(",
        "has(",
        "opt_u32(",
        "opt_usize(",
        "opt_i64(",
        "opt_f64(",
        "opt_time(",
    ];

    fn parser_flags(sources: &[(String, String)]) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for (file, src) in sources {
            for reader in READERS {
                let mut from = 0;
                while let Some(at) = src[from..].find(reader) {
                    let start = from + at + reader.len();
                    from = start;
                    // Only a literal argument counts: `f.take(name)` and
                    // `std::mem::take(&mut x)` have no quote before the
                    // argument list closes.
                    let arg = &src[start..];
                    let end = arg.find([')', '\n']).unwrap_or(arg.len());
                    let window = &arg[..end];
                    let Some(open) = window.find('"') else {
                        continue;
                    };
                    let after = &window[open + 1..];
                    let Some(close) = after.find('"') else {
                        continue;
                    };
                    let name = &after[..close];
                    assert!(
                        !name.is_empty()
                            && name.bytes().all(|b| b.is_ascii_lowercase() || b == b'-'),
                        "{file}: {reader} read a non-flag literal {name:?}"
                    );
                    out.insert(name.to_string());
                }
            }
        }
        out
    }

    fn clap_flags() -> BTreeSet<String> {
        fn walk(cmd: &clap::Command, out: &mut BTreeSet<String>) {
            for arg in cmd.get_arguments() {
                if let Some(long) = arg.get_long()
                    && !matches!(long, "help" | "version")
                {
                    out.insert(long.to_string());
                }
            }
            for sub in cmd.get_subcommands() {
                walk(sub, out);
            }
        }
        let mut out = BTreeSet::new();
        walk(&Cli::command(), &mut out);
        out
    }

    // `:speed --rate` is the TUI spelling of clap's positional `speed RATE`.
    const PARSER_ONLY: &[&str] = &["rate"];
    let declared = clap_flags();
    let parser = parser_flags(&parse_sources());
    let missing: Vec<&String> = parser
        .iter()
        .filter(|f| !declared.contains(*f) && !PARSER_ONLY.contains(&f.as_str()))
        .collect();
    assert!(
        missing.is_empty(),
        "the shared parser reads flags no clap verb declares: {missing:?}"
    );
    // `BOOL_FLAGS` also covers TUI/process-only flags (`dump` on `edit`), so
    // its clap membership is checked by the forward test in the default build.
}

/// The flag reverse scan reads every `.rs` in `action/parse`; pin that set to
/// the module declarations in `parse/mod.rs` so a new verb module cannot be
/// omitted from the scan (and a dead undeclared file cannot hide there).
#[test]
fn the_shared_parser_scan_covers_every_parse_module() {
    let mod_src = std::fs::read_to_string(parse_dir().join("mod.rs")).expect("read parse/mod.rs");
    let mut declared = vec!["parse/mod.rs".to_string()];
    for line in mod_src.lines() {
        let line = line.trim();
        let rest = line
            .strip_prefix("mod ")
            .or_else(|| line.strip_prefix("pub mod "));
        if let Some(name) = rest.and_then(|rest| rest.strip_suffix(';')) {
            declared.push(format!("parse/{}.rs", name.trim()));
        }
    }
    declared.sort();
    let scanned: Vec<String> = parse_sources().into_iter().map(|(file, _)| file).collect();
    assert_eq!(
        scanned, declared,
        "parse source scan drifted from parse/mod.rs module declarations"
    );
}
