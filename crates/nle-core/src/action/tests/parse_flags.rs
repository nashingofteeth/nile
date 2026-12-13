//! Number/flag forms the CLI and `:cmd` share, so a parser-only spelling or
//! a clap-only numeric form cannot drift unnoticed.

use super::*;

#[test]
fn a_source_note_refuses_stray_timeline_flags() {
    for spec in [
        "annotation add hi --asset 1 --time 0 --at 2",
        "annotation add hi --asset 1 --time 0 --to 2",
        "annotation add hi --asset 1 --time 0 --track abc",
    ] {
        assert!(parse(spec, &defaults()).is_err(), "{spec} parsed");
    }
    // `--track` is inert on a source note but still validated (the CLI's old
    // contract); `--at`/`--to` are not part of that form.
    assert!(
        parse(
            "annotation add hi --asset 1 --time 0 --track 0",
            &defaults()
        )
        .is_ok()
    );
}

#[test]
fn transition_lengths_accept_the_cli_number_forms() {
    assert!(parse("transition --at 1 --percent 1e3", &defaults()).is_ok());
    assert!(parse("transition --at 1 --percent 5.", &defaults()).is_ok());
    // A negative frame count is the model's refusal, not the parser's.
    assert!(parse("transition --at 1 --frames -1", &defaults()).is_ok());
    assert!(parse("transition --at 1 --percent 0", &defaults()).is_err());
}
