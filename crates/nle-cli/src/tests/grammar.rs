use super::*;

/// One valid argv per catalog slot, in slot order. Shared by the parity
/// sweep and the clap-tree coverage guard so a flag counted as pinned is
/// actually cross-parsed by the sweep. `speed` and `remove` are separate:
/// their CLI spelling takes a positional where `:cmd` takes a flag.
const PARITY_CASES: &[&[&str]] = &[
    &["trim-in", "--at", "2", "--track", "2", "--ripple"],
    &["trim-out", "--at", "1"],
    &["split", "--at", "1.5"],
    &["gap", "--at", "1", "--frames", "3"],
    &["delete", "--at", "2"],
    &["yank", "--clip", "7"],
    &["paste", "--at", "1", "--ripple"],
    &[
        "extend", "--seg", "1", "--edge", "out", "--to", "3", "--track", "2",
    ],
    &["purge-stumps", "--track", "2"],
    &["track", "add", "audio"],
    &["track", "mute", "2"],
    &["track", "rm", "2"],
    &["media", "rm", "3"],
    &["undo"],
    &["redo"],
    &["transition", "fade", "--at", "3", "--frames", "15"],
    &[
        "effect",
        "eq",
        "--clip",
        "1",
        "--brightness",
        "0.5",
        "--saturation",
        "0.8",
    ],
    &["effect", "rm", "--clip", "1", "--index", "0"],
    &["effect", "clear", "--clip", "1"],
    &["delete", "--from-seg", "1", "--to-seg", "2"],
    &["yank", "--from-seg", "1", "--to-seg", "2"],
    &["paste", "--range", "--at", "3"],
    &["annotation", "add", "hi", "--asset", "1", "--time", "0"],
    &["annotation", "rm", "1"],
    &["annotation", "resolve", "1"],
    &["annotation", "add", "hi", "--timeline", "--at", "1"],
    &[
        "effect", "crop", "--clip", "1", "--at", "1", "--x", "10", "--w", "90",
    ],
];

/// Valid argvs for flags the one-per-slot sweep does not name: alternative
/// value spellings (`--dur`, `--percent`, `--seg`, `--edge head|tail`,
/// `--flag=value`) and the annotation-check / effect flag sets. Each is
/// cross-parsed through clap and `:cmd`; the coverage guard counts its flags
/// as pinned.
const EXTRA_CASES: &[&[&str]] = &[
    // `transition` takes `--percent` (retime) or `--dur`, not only frames.
    &["transition", "fade", "--at", "3", "--percent", "50"],
    &["transition", "dissolve", "--at", "3", "--dur", "0.5"],
    // `gap` takes seconds as well as frames.
    &["gap", "--at", "1", "--dur", "2.5"],
    // `--seg` is a segment index; the canonical sweep uses `--clip`.
    &["delete", "--seg", "3"],
    &["yank", "--seg", "1"],
    // `--edge` accepts head/tail as aliases for in/out.
    &["extend", "--clip", "1", "--edge", "head", "--to", "2"],
    &["extend", "--seg", "1", "--edge", "tail", "--to", "2"],
    // clap's inline `--flag=value` spelling survives the `:cmd` tokenizer.
    &["split", "--at=1.5"],
    &["gap", "--at=1", "--frames=3"],
    // annotation: a group source, a marker, and one argv per check that owns
    // a flag the canonical sweep does not name.
    &["annotation", "add", "hi", "--group", "1", "--time", "0"],
    &[
        "annotation",
        "add",
        "--marker",
        "Intro",
        "--timeline",
        "--at",
        "1",
    ],
    &[
        "annotation",
        "add",
        "--expect",
        "cam",
        "--timeline",
        "--at",
        "1",
        "--asset",
        "1",
        "--tolerance-frames",
        "2",
    ],
    &[
        "annotation",
        "add",
        "--expect",
        "crop-stable",
        "--timeline",
        "--at",
        "1",
        "--max-move",
        "10",
        "--no-hold-size",
    ],
    &[
        "annotation",
        "add",
        "--expect",
        "work-in-frame",
        "--timeline",
        "--at",
        "1",
        "--margin",
        "5",
    ],
    &[
        "annotation",
        "add",
        "--expect",
        "subject-in-frame",
        "--timeline",
        "--at",
        "1",
        "--asset",
        "1",
        "--product",
        "a1-abc",
        "--label",
        "person",
        "--subject-id",
        "0",
        "--min-confidence",
        "0.5",
    ],
    &[
        "annotation",
        "add",
        "--expect",
        "words-complete",
        "--timeline",
        "--at",
        "1",
        "--min-coverage",
        "1",
        "--transcript",
        "t1-abc",
    ],
    &[
        "annotation",
        "add",
        "--expect",
        "no-sliver",
        "--timeline",
        "--at",
        "1",
        "--asset",
        "1",
        "--min-frames",
        "2",
    ],
    // effect flags outside the canonical eq/crop pair.
    &["effect", "eq", "--clip", "1", "--contrast", "1.2"],
    &[
        "effect", "crop", "--clip", "1", "--x", "10", "--y", "10", "--w", "80", "--h", "80",
    ],
    &[
        "effect",
        "crop",
        "--clip",
        "1",
        "--at",
        "1",
        "--x",
        "10",
        "--y",
        "10",
        "--w",
        "80",
        "--h",
        "80",
        "--ease",
        "smoothstep",
    ],
    &["effect", "lut", "--clip", "1", "--path", "a.cube"],
];

/// The three layers a front-end shares: clap's spelling, `to_action`'s
/// mapping, and the `Action` wire form `nle-protocol` sends. The
/// slot-reachability test builds `Cmd` values directly, so a mis-wired
/// long flag (two arguments naming one field) would slip past it.
#[test]
fn clap_spellings_survive_the_action_wire_form() {
    let argv: &[&[&str]] = &[
        // `--at`, `--track` and `--ripple` in one command.
        &["trim-in", "--at", "2", "--track", "2", "--ripple"],
        &["split", "--at", "1.5"],
        // The three ways to address a segment.
        &["delete", "--at", "2"],
        &["delete", "--clip", "7", "--ripple"],
        &["delete", "--seg", "3"],
        &["delete", "--from-seg", "1", "--to-seg", "2"],
        // `--edge out`, and `--edge in` on a clip id.
        &[
            "extend", "--seg", "1", "--edge", "out", "--to", "3", "--track", "2",
        ],
        &["extend", "--clip", "1", "--edge", "in", "--to", "2"],
        // The two gap lengths.
        &["gap", "--at", "1", "--frames", "3"],
        &["gap", "--at", "1", "--dur", "2.5"],
        // Speed is a percentage on the CLI, a rate in the model.
        &["speed", "1", "200"],
        // One effect's argument set.
        &[
            "effect",
            "eq",
            "--clip",
            "1",
            "--brightness",
            "0.5",
            "--saturation",
            "0.8",
        ],
        // One named transition kind.
        &["transition", "fade", "--at", "3", "--frames", "15"],
    ];
    for argv in argv {
        let action = clap_action(argv);
        let json = serde_json::to_string(&action).expect("serialize the action");
        let back: Action = serde_json::from_str(&json).expect("deserialize the action");
        assert_eq!(action, back, "{argv:?} does not survive {json}");
    }
    // A defaulted `--track` is track 1, not a distinct spelling.
    assert_eq!(
        clap_action(&["split", "--at", "1"]),
        clap_action(&["split", "--at", "1", "--track", "1"]),
        "an omitted --track must mean track 1"
    );
}

/// Parse an argv through clap and `to_action`, expecting the action layer to
/// refuse it. Returns the refusal message.
fn clap_refusal(argv: &[&str]) -> String {
    let mut full = vec!["nile"];
    full.extend_from_slice(argv);
    let cli = Cli::try_parse_from(&full).unwrap_or_else(|e| panic!("clap {argv:?}: {e}"));
    match to_action(&cli.command) {
        Some(Err(e)) => e,
        Some(Ok(action)) => panic!("{argv:?} was accepted as {action:?}"),
        None => panic!("{argv:?} is not an edit command"),
    }
}

// `effect rm/clear` accept clap's whole `Effect` shape, so a flag the verb
// does not use must be named, not silently ignored. `:effect` already
// refuses them via `Flags::finish`; the tests pin both front-ends.
#[test]
fn stray_effect_flags_are_refused() {
    let defaults = nle_core::ParseDefaults::default();
    let cases: &[(&[&str], &str)] = &[
        (&["effect", "rm", "--clip", "1", "--at", "2"], "--at"),
        (&["effect", "rm", "--clip", "1", "--w", "10"], "--w"),
        (&["effect", "rm", "--clip", "1", "--x", "10"], "--x"),
        (
            &["effect", "rm", "--clip", "1", "--brightness", "0.5"],
            "--brightness",
        ),
        (
            &["effect", "rm", "--clip", "1", "--path", "a.cube"],
            "--path",
        ),
        (
            &["effect", "clear", "--clip", "1", "--index", "3"],
            "--index",
        ),
        (&["effect", "clear", "--clip", "1", "--at", "2"], "--at"),
        (&["effect", "clear", "--clip", "1", "--h", "10"], "--h"),
        (
            &["effect", "clear", "--clip", "1", "--saturation", "2"],
            "--saturation",
        ),
        (
            &["effect", "clear", "--clip", "1", "--ease", "linear"],
            "--ease",
        ),
    ];
    for (argv, flag) in cases {
        let msg = clap_refusal(argv);
        assert!(msg.contains(flag), "{argv:?}: {msg}");
        assert!(
            nle_core::action::parse(&argv.join(" "), &defaults).is_err(),
            "{argv:?} must be refused by `:effect` too"
        );
    }
}

#[test]
fn speed_is_a_percentage_not_a_ratio() {
    // The CLI's `speed` argument is a percentage: `1` is 0.01×, never
    // 1×, and a rational like `3/2` is refused rather than read as 1.5×.
    let one = parse_speed_arg("1").unwrap();
    assert_eq!(one, Seconds::new(1, 100));
    assert_eq!(nle_core::time::format_seconds(&one), "0.01");
    assert_eq!(parse_speed_arg("100").unwrap(), Seconds::from_integer(1));
    assert!(
        parse_speed_arg("3/2").is_err(),
        "a ratio is not a percentage"
    );
}

/// The same argv must mean the same action whether clap parsed it
/// (through [`to_action`]) or the shared `:cmd` grammar did. The
/// reachability test builds `Cmd` values directly, so a long flag wired
/// to the wrong field (`--track` feeding `clip`, say) can still pass it;
/// this sweep parses one argv per catalog slot both ways with
/// CLI-equivalent defaults (an omitted `--track` is track 1 → 0 on both
/// sides; every `--at` is explicit). For every case but `speed` the
/// `:cmd` line is the argv itself, so the flags cannot drift between the
/// two lists.
#[test]
fn same_flags_parse_identically_in_cli_and_catalog() {
    let defaults = nle_core::ParseDefaults::default();
    let mut seen = vec![false; nle_core::action::SLOTS];
    let mut check = |argv: &[&str], colon: &str| {
        let cli = clap_action(argv);
        let catalog =
            nle_core::action::parse(colon, &defaults).unwrap_or_else(|e| panic!("{colon:?}: {e}"));
        assert_eq!(cli, catalog, "{argv:?} and {colon:?} disagree");
        let slot = cli.slot();
        assert!(!seen[slot], "{argv:?} duplicates slot {slot}");
        seen[slot] = true;
    };
    for argv in PARITY_CASES {
        check(argv, &argv.join(" "));
    }
    // `speed` is the one slot whose CLI takes the clip id positionally
    // and the percentage as a second positional; `:cmd` spells the id
    // `--clip`.
    check(&["speed", "1", "200"], "speed 200 --clip 1");
    assert!(seen.iter().all(|&s| s), "uncovered slots: {seen:?}");

    // A negative number or timecode is the catalog's own parse, not clap's
    // argument error: `--time -1:00` / `--at -1:00` / `--to -1:00` must
    // reach the same action as `:cmd`. They reuse the two annotation slots,
    // so they are parity-only.
    for argv in [
        &["annotation", "add", "hi", "--asset", "1", "--time", "-1:00"][..],
        &["annotation", "add", "hi", "--timeline", "--at", "-1:00"][..],
        &[
            "annotation",
            "add",
            "hi",
            "--timeline",
            "--at",
            "1",
            "--to",
            "-1:00",
        ][..],
    ] {
        assert_eq!(
            clap_action(argv),
            nle_core::action::parse(&argv.join(" "), &defaults).unwrap(),
            "{argv:?} and its `:cmd` line disagree"
        );
    }

    // `:speed --rate` is a deliberate `:cmd` superset of the CLI's
    // positional percentage (the `R` prompt's spelling); it must mean
    // the same action, not a second grammar.
    assert_eq!(
        nle_core::action::parse("speed --rate 200 --clip 1", &defaults).unwrap(),
        nle_core::action::parse("speed 200 --clip 1", &defaults).unwrap(),
        ":speed --rate is the same action as the positional rate"
    );

    // `nile remove` is the other verb whose CLI spelling differs: its
    // clip id is positional, and it lands on `Delete`.
    assert_eq!(
        clap_action(&["remove", "1", "--ripple"]),
        nle_core::action::parse("delete --clip 1 --ripple", &defaults).unwrap()
    );
    // An omitted `--track` is track 1 on both sides (0 in the model).
    assert_eq!(
        clap_action(&["split", "--at", "1"]),
        nle_core::action::parse("split --at 1", &defaults).unwrap()
    );
}

/// The sweep above parses one argv per slot, so alternative spellings of
/// the same flag (`--dur` for a gap, `--seg`, `--edge head|tail`,
/// `--percent`, inline `--flag=value`) and the annotation-check / effect
/// flag sets need their own lines. Each must produce one `Action` from both
/// clap and `:cmd`; the canonical spelling already in the sweep pins the
/// flag's field, and the coverage guard below counts these flags as pinned.
#[test]
fn alternative_flag_spellings_parse_identically_in_cli_and_catalog() {
    let defaults = nle_core::ParseDefaults::default();
    for argv in EXTRA_CASES {
        let cli = clap_action(argv);
        let catalog = nle_core::action::parse(&argv.join(" "), &defaults)
            .unwrap_or_else(|e| panic!("{argv:?}: {e}"));
        assert_eq!(cli, catalog, "{argv:?} and its `:cmd` line disagree");
    }
}

/// Every clap option under a verb the `:cmd` grammar shares must be pinned by
/// a table or by a valid argv above. Without this, a flag added to clap alone
/// is accepted there and refused by `:cmd` (or silently means something
/// else), and the one-argv-per-slot sweep never names it. Walk the clap
/// command tree rather than maintain a second list: a verb the shared grammar
/// does not know is a process/query command with no `:cmd` counterpart, so
/// its flags cannot drift between the two front-ends.
#[test]
fn every_action_clap_flag_is_pinned_by_a_case_or_table() {
    use clap::CommandFactory as _;
    use std::collections::BTreeSet;

    // `--project`/`-p` is the global project selector, outside every verb's
    // grammar (clap propagates it into the subcommands this walk visits).
    const GLOBAL: &[&str] = &["project", "p"];

    let defaults = nle_core::ParseDefaults::default();
    // A verb is shared when `:cmd` knows it. `remove` is the CLI's spelling of
    // `:delete`; its only option is the strict bool `--ripple`.
    fn shared(path: &str, defaults: &nle_core::ParseDefaults) -> bool {
        path == "remove"
            || !matches!(
                nle_core::action::parse(path, defaults),
                Err(nle_core::ParseError::Unknown(_))
            )
    }

    let mut pinned = BTreeSet::new();
    for flag in nle_core::action::BOOL_FLAGS {
        pinned.insert((*flag).to_string());
    }
    for flag in nle_core::action::OPTIONAL_BOOL_FLAGS {
        pinned.insert((*flag).to_string());
    }
    for (short, long) in nle_core::action::SHORT_FLAGS {
        pinned.insert((*short).to_string());
        pinned.insert((*long).to_string());
    }
    fn add_argv(argv: &[&str], pinned: &mut BTreeSet<String>) {
        for tok in argv {
            if let Some(long) = tok.strip_prefix("--") {
                let name = long.split('=').next().unwrap_or(long);
                if !name.is_empty() {
                    pinned.insert(name.to_string());
                }
            } else if let Some(short) = tok.strip_prefix('-')
                && !short.is_empty()
                && !short.starts_with('-')
                && !short.chars().next().is_some_and(|c| c.is_ascii_digit())
            {
                pinned.insert(short.to_string());
            }
        }
    }
    for argv in PARITY_CASES.iter().chain(EXTRA_CASES) {
        add_argv(argv, &mut pinned);
    }
    // The two CLI-shaped spellings are cross-parsed separately in the sweep.
    add_argv(&["speed", "1", "200"], &mut pinned);
    add_argv(&["remove", "1", "--ripple"], &mut pinned);

    fn collect(
        cmd: &clap::Command,
        path: &str,
        defaults: &nle_core::ParseDefaults,
        pinned: &BTreeSet<String>,
        uncovered: &mut Vec<String>,
    ) {
        for sub in cmd.get_subcommands() {
            let sub_path = if path.is_empty() {
                sub.get_name().to_string()
            } else {
                format!("{path} {}", sub.get_name())
            };
            if !shared(&sub_path, defaults) {
                continue;
            }
            for arg in sub.get_arguments() {
                if matches!(arg.get_id().as_str(), "help" | "version") {
                    continue;
                }
                if let Some(long) = arg.get_long()
                    && !pinned.contains(long)
                    && !GLOBAL.contains(&long)
                {
                    uncovered.push(format!("--{long} ({sub_path})"));
                }
                if let Some(short) = arg.get_short() {
                    let short = short.to_string();
                    if !pinned.contains(&short) && !GLOBAL.contains(&short.as_str()) {
                        uncovered.push(format!("-{short} ({sub_path})"));
                    }
                }
            }
            collect(sub, &sub_path, defaults, pinned, uncovered);
        }
    }

    let root = Cli::command();
    let mut uncovered = Vec::new();
    collect(&root, "", &defaults, &pinned, &mut uncovered);
    uncovered.sort();
    uncovered.dedup();
    assert!(
        uncovered.is_empty(),
        "clap flags with no `:cmd` parity case or table: {uncovered:?}"
    );
}

/// The `:cmd` tokenizer's strict-bool list is only a mirror of clap if
/// every strict clap bool is on it. Walk clap's command tree rather than
/// write a second hand list: an option with a long spelling and clap's
/// `SetTrue` action is a strict bool, and a missing one means
/// `--flag=false` is tokenized as a value (so `take_bool` reads `true`).
#[test]
fn every_clap_strict_bool_is_a_strict_colon_bool() {
    use clap::CommandFactory as _;

    fn long_bools(cmd: &clap::Command, out: &mut Vec<String>) {
        for arg in cmd.get_arguments() {
            // Help/version are generated only when the command is built;
            // positionals have no long spelling, and a value-taking
            // option (including `--normalize [BOOL]`) is not `SetTrue`.
            if let Some(long) = arg.get_long()
                && matches!(arg.get_action(), clap::ArgAction::SetTrue)
                && !matches!(arg.get_id().as_str(), "help" | "version")
            {
                out.push(long.to_string());
            }
        }
        for sub in cmd.get_subcommands() {
            long_bools(sub, out);
        }
    }

    let mut clap_bools = Vec::new();
    long_bools(&Cli::command(), &mut clap_bools);
    clap_bools.sort();
    clap_bools.dedup();
    for flag in &clap_bools {
        assert!(
            nle_core::action::BOOL_FLAGS.contains(&flag.as_str()),
            "--{flag} is a strict clap bool but missing from BOOL_FLAGS"
        );
    }
    // Size parity catches an entry with no clap twin as well as a vacuous
    // walk; `--dump` exists only with the `tui` feature.
    assert_eq!(
        clap_bools.len(),
        nle_core::action::BOOL_FLAGS.len() - usize::from(!cfg!(feature = "tui")),
        "the clap walk and BOOL_FLAGS must name the same flags: {clap_bools:?}"
    );
    // `--normalize` is the optional pair (`[BOOL]`), so it takes a value
    // and must not be treated as strict.
    assert!(!clap_bools.iter().any(|flag| flag == "normalize"));
    assert!(!nle_core::action::BOOL_FLAGS.contains(&"normalize"));
}

/// Clap refuses `--flag=false` for a strict bool; the shared tokenizer
/// must refuse the same spelling, or the two front-ends disagree about
/// what a flag means. One valid argv per strict flag: the bare form
/// parses, the inline form does not.
#[test]
fn clap_and_colon_agree_that_strict_bools_take_no_value() {
    assert!(
        Cli::try_parse_from(["nile", "paste", "--at", "3", "--range=false"]).is_err(),
        "clap must refuse an inline value on a strict bool"
    );

    let cases: &[(&str, &[&str])] = &[
        ("unset", &["default", "--unset"]),
        ("force", &["init", "--force"]),
        ("ripple", &["delete", "--at", "3", "--ripple"]),
        ("range", &["paste", "--at", "3", "--range"]),
        ("json", &["show", "--json"]),
        ("maps", &["show", "--json", "--maps"]),
        ("append", &["detect-edits", "in.mp4", "--append"]),
        ("no-gaps", &["detect-edits", "in.mp4", "--no-gaps"]),
        ("video-only", &["detect-edits", "in.mp4", "--video-only"]),
        ("list", &["detect-edits", "in.mp4", "--list"]),
        ("stdio", &["serve", "--stdio"]),
        (
            "copy",
            &[
                "trim", "in.mp4", "--in", "0", "--out", "1", "-o", "out.mp4", "--copy",
            ],
        ),
        ("dry-run", &["cache", "prune", "--dry-run"]),
        (
            "timeline",
            &["annotation", "add", "hi", "--timeline", "--at", "1"],
        ),
        (
            "no-hold-size",
            &[
                "annotation",
                "add",
                "--expect",
                "crop-stable",
                "--timeline",
                "--at",
                "1",
                "--no-hold-size",
            ],
        ),
        (
            "black",
            &[
                "annotation",
                "add",
                "--expect",
                "absent",
                "--timeline",
                "--at",
                "1",
                "--black",
            ],
        ),
    ];

    let check = |flag: &str, argv: &[&str]| {
        assert!(
            nle_core::action::BOOL_FLAGS.contains(&flag),
            "--{flag} has no strict-bool entry"
        );
        let mut bare = vec!["nile"];
        bare.extend_from_slice(argv);
        Cli::try_parse_from(&bare)
            .unwrap_or_else(|e| panic!("nile {} should parse: {e}", argv.join(" ")));

        let spell = format!("--{flag}");
        let inline: Vec<String> = argv
            .iter()
            .map(|arg| {
                if *arg == spell {
                    format!("{spell}=false")
                } else {
                    (*arg).to_string()
                }
            })
            .collect();
        let mut full = vec!["nile".to_string()];
        full.extend(inline.iter().cloned());
        assert!(
            Cli::try_parse_from(&full).is_err(),
            "clap accepted {spell}=false"
        );
        match nle_core::action::split_args(&inline.join(" ")) {
            Err(nle_core::ParseError::Invalid(msg)) => assert!(
                msg.contains(&format!("--{flag} takes no value")),
                "{spell}=false: {msg}"
            ),
            _ => panic!("{spell}=false was accepted"),
        }
    };
    for &(flag, argv) in cases {
        check(flag, argv);
    }
    // `edit` exists only with the `tui` feature, so this entry cannot sit
    // in the shared slice without a `mut` that is unused headless.
    #[cfg(feature = "tui")]
    check("dump", &["edit", "--dump"]);
}

/// Parsing and wire round-tripping are not enough: a flag can survive both
/// while mapping to the wrong unit or a default. Pin the ambiguous
/// spellings by value.
#[test]
fn clap_spellings_map_to_their_values() {
    match clap_action(&["speed", "1", "200"]) {
        Action::SetSpeed { track, clip, rate } => {
            assert_eq!(track, 0, "track is 0-based in the model");
            assert_eq!(clip, 1);
            assert_eq!(rate, Seconds::from_integer(2), "200% is 2×");
        }
        other => panic!("speed 200 parsed as {other:?}"),
    }
    match clap_action(&["gap", "--at", "1", "--frames", "3"]) {
        Action::InsertGap { len, .. } => assert_eq!(len, GapLen::Frames(3)),
        other => panic!("gap --frames parsed as {other:?}"),
    }
    // `--dur` is seconds (5/2), never frames.
    match clap_action(&["gap", "--at", "1", "--dur", "2.5"]) {
        Action::InsertGap { len, .. } => assert_eq!(len, GapLen::Seconds(2.5)),
        other => panic!("gap --dur parsed as {other:?}"),
    }
    match clap_action(&["transition", "fade", "--at", "3", "--frames", "15"]) {
        Action::Transition { kind, .. } => {
            assert_eq!(
                kind,
                nle_core::TransitionKind::FadeBlack,
                "fade is FadeBlack"
            );
        }
        other => panic!("transition fade parsed as {other:?}"),
    }
    // The effect's arguments reach the effect, with `contrast` left at its
    // neutral default rather than dropped.
    let Action::AddEffect { effect, .. } = clap_action(&[
        "effect",
        "eq",
        "--clip",
        "1",
        "--brightness",
        "0.5",
        "--saturation",
        "0.8",
    ]) else {
        panic!("effect eq is not an AddEffect");
    };
    assert_eq!(
        effect,
        nle_core::timeline::Effect::Eq {
            brightness: 0.5,
            contrast: 1.0,
            saturation: 0.8,
        }
    );
    match clap_action(&[
        "effect",
        "crop",
        "--clip",
        "1",
        "--at",
        "1",
        "--x",
        "10",
        "--w",
        "90",
        "--ease",
        "smoothstep",
    ]) {
        Action::CropKey { ease, .. } => {
            assert_eq!(ease, nle_core::timeline::Ease::Smoothstep)
        }
        other => panic!("crop --ease parsed as {other:?}"),
    }

    // The three addressing flags land on three different target shapes.
    let target = |argv: &[&str]| match clap_action(argv) {
        Action::Delete { target, .. } => target,
        other => panic!("{argv:?} parsed as {other:?}"),
    };
    assert_eq!(target(&["delete", "--at", "2"]), Target::At(2.0));
    assert_eq!(target(&["delete", "--clip", "7"]), Target::Clip(7));
    assert_eq!(target(&["delete", "--seg", "3"]), Target::Segment(3));
}

#[test]
fn ease_is_rejected_on_effect_rm_and_clear() {
    for argv in [
        &["effect", "clear", "--clip", "1", "--ease", "smoothstep"][..],
        &["effect", "rm", "--clip", "1", "--ease", "smoothstep"][..],
    ] {
        let mut full = vec!["nile"];
        full.extend_from_slice(argv);
        let cli = Cli::try_parse_from(&full).unwrap_or_else(|e| panic!("clap {argv:?}: {e}"));
        let result =
            to_action(&cli.command).unwrap_or_else(|| panic!("{argv:?} is not an edit command"));
        assert!(result.is_err(), "{argv:?} accepted --ease: {result:?}");
    }
}
