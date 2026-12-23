use super::*;

/// Parse an argv through clap and `catalog_action`, expecting the shared
/// builder to refuse it. Returns the refusal message.
fn clap_refusal(argv: &[&str]) -> String {
    let mut full: Vec<std::ffi::OsString> = vec![std::ffi::OsString::from("nile")];
    full.extend(argv.iter().map(std::ffi::OsString::from));
    let cli = Cli::try_parse_from(full.clone()).unwrap_or_else(|e| panic!("clap {argv:?}: {e}"));
    match catalog_action(&cli, &full) {
        Err(e) => e,
        Ok(action) => panic!("{argv:?} was accepted as {action:?}"),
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
        // Flags owned by another effect kind are named, not silently dropped.
        (
            &["effect", "crop", "--clip", "1", "--brightness", "0.5"],
            "--brightness",
        ),
        (
            &["effect", "scale", "--clip", "1", "--path", "a.cube"],
            "--path",
        ),
        (&["effect", "offset", "--clip", "1", "--w", "10"], "--w"),
        (&["effect", "eq", "--clip", "1", "--x", "10"], "--x"),
        (&["effect", "lut", "--clip", "1", "--x", "10"], "--x"),
        // `--index` is meaningless on a keyframe form.
        (
            &["effect", "crop", "--clip", "1", "--at", "1", "--index", "0"],
            "--index",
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
