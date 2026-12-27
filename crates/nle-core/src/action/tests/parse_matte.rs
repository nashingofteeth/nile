//! `effect matte` parsing, defaults and validation bounds.

use super::*;

#[test]
fn matte_parses_defaults_keys_and_refuses_bounds() {
    let d = ParseDefaults::default();
    let Action::AddEffect { effect, .. } =
        parse("effect matte --clip 1 --x 25 --y 25 --w 50 --h 50", &d).unwrap()
    else {
        panic!("expected an effect")
    };
    assert_eq!(effect, Effect::matte(25.0, 25.0, 50.0, 50.0, 10.0));
    let Action::AddEffect { effect, .. } = parse("effect matte --clip 1", &d).unwrap() else {
        panic!("expected an effect")
    };
    assert_eq!(effect, Effect::matte(0.0, 0.0, 100.0, 100.0, 10.0));

    let Action::EffectKey { params, .. } = parse(
        "effect matte --clip 1 --at 1 --x 10 --y 5 --w 70 --h 60 --feather 0",
        &d,
    )
    .unwrap() else {
        panic!("expected a key")
    };
    assert_eq!(
        params,
        EffectKeyParams::Matte {
            x: 10.0,
            y: 5.0,
            w: 70.0,
            h: 60.0,
            feather: 0.0,
        }
    );

    for spec in [
        "effect matte --clip 1 --x -1",
        "effect matte --clip 1 --x 100",
        "effect matte --clip 1 --y 100",
        "effect matte --clip 1 --w 0",
        "effect matte --clip 1 --x 60 --w 50",
        "effect matte --clip 1 --y 60 --h 50",
        "effect matte --clip 1 --feather -1",
        "effect matte --clip 1 --feather 101",
        "effect matte --clip 1 --brightness 0.5",
    ] {
        assert!(
            matches!(parse(spec, &d), Err(ParseError::Invalid(_))),
            "{spec:?} was accepted"
        );
    }
    let err = parse("effect matte --clip 1 --x 60 --w 50", &d)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("matte x + width must be at most 100%"),
        "{err}"
    );
}
