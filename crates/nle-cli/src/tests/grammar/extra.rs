#[test]
fn dip_clap_spelling_keeps_its_color() {
    use super::*;
    match clap_action(&["transition", "dip", "--at", "3", "--color", "#12abff"]) {
        Action::Transition {
            kind: Some(nle_core::TransitionKind::Dip { color }),
            ..
        } => assert_eq!((color.r, color.g, color.b), (0x12, 0xab, 0xff)),
        other => panic!("expected a dip, got {other:?}"),
    }
}

#[test]
fn the_long_version_names_every_schema() {
    let text = crate::cli::long_version();
    for want in [
        format!("project v{}", nle_core::project::PROJECT_VERSION),
        format!("history v{}", nle_core::edit::HISTORY_VERSION),
        format!("protocol v{}", nle_protocol::PROTOCOL_VERSION),
        format!("render {}", crate::proxy::RENDER_VERSION),
        format!("evidence {}", crate::cmd::frames::EVIDENCE_VERSION),
    ] {
        assert!(text.contains(&want), "missing {want:?} in {text:?}");
    }
}

#[test]
fn job_cancel_requires_an_id_or_batch_at_clap_parse_time() {
    use super::*;

    let parses = |argv: &[&str]| {
        let mut full: Vec<std::ffi::OsString> = vec![std::ffi::OsString::from("nile")];
        full.extend(argv.iter().map(std::ffi::OsString::from));
        Cli::try_parse_from(full)
    };
    assert!(
        parses(&["job", "cancel"]).is_err(),
        "bare job cancel must fail before connecting"
    );
    assert!(parses(&["job", "cancel", "1"]).is_ok());
    assert!(parses(&["job", "cancel", "--batch", "review-7"]).is_ok());
    assert!(
        parses(&["job", "cancel", "1", "--batch", "review-7"]).is_err(),
        "id and --batch conflict"
    );
}

/// A `:cmd` line for an argv: JSON-valued flags need shell-style single
/// quotes so the tokenizer keeps their double quotes intact.
pub(super) fn colon_spec(argv: &[&str]) -> String {
    let mut out = Vec::new();
    let mut i = 0;
    while i < argv.len() {
        let tok = argv[i];
        if matches!(tok, "--video" | "--audio") && i + 1 < argv.len() {
            out.push(format!("{tok} '{}'", argv[i + 1]));
            i += 2;
        } else if let Some((flag, value)) = tok.split_once('=')
            && matches!(flag, "--video" | "--audio")
        {
            out.push(format!("{flag}='{value}'"));
            i += 1;
        } else {
            out.push(tok.to_string());
            i += 1;
        }
    }
    out.join(" ")
}
