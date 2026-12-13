//! Trim targeting and transition-length parsing: `--at` names the edge,
//! `--clip`/`--seg` name the segment, and a length must be positive.

use super::*;

#[test]
fn trim_targets_are_stable_and_exclusive() {
    // `--at` names the new edge; `--clip`/`--seg` name the segment that must
    // contain it. Omitting both keeps the positional rule.
    assert_eq!(
        parse("trim-in --at 2 --clip 3", &defaults()),
        Ok(Action::TrimIn {
            track: 5,
            at: 2.0,
            ripple: false,
            target: Some(TrimTarget::Clip(3)),
        })
    );
    assert_eq!(
        parse("trim-out --at 1 --seg 0 --ripple", &defaults()),
        Ok(Action::TrimOut {
            track: 5,
            at: 1.0,
            ripple: true,
            target: Some(TrimTarget::Segment(0)),
        })
    );
    assert_eq!(
        parse("trim-out --at 1", &defaults()),
        Ok(Action::TrimOut {
            track: 5,
            at: 1.0,
            ripple: false,
            target: None,
        })
    );
    assert!(parse("trim-in --at 2 --clip 3 --seg 1", &defaults()).is_err());
    // `--at` is still required even with a stable target.
    assert!(
        parse(
            "trim-in --clip 3",
            &ParseDefaults {
                at: None,
                ..defaults()
            }
        )
        .is_err()
    );
}

#[test]
fn a_transition_needs_a_positive_length() {
    for spec in [
        "transition --at 2 --frames 0",
        "transition --at 2 --frames -5",
        "transition --at 2 --dur 0",
        "transition --at 2 --dur -1",
    ] {
        match parse(spec, &defaults()) {
            Err(ParseError::Invalid(message)) => {
                assert!(message.contains("must be positive"), "{spec}: {message}");
            }
            other => panic!("{spec} should need a positive length, got {other:?}"),
        }
    }
}
