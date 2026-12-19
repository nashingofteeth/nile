//! `effect eq` colour-control parsing and validation.

use super::*;

#[test]
fn effect_eq_colour_flags_parse_validate_and_chain() {
    let Action::AddEffect { effect, .. } = parse(
        "effect eq --clip 1 --brightness 0.1 --contrast 1.2 --saturation 0.9 \
         --temperature 4000 --tint 0.25 --highlights -0.3 --shadows 0.4",
        &defaults(),
    )
    .unwrap() else {
        panic!("expected an effect")
    };
    assert_eq!(
        effect,
        Effect::Eq {
            brightness: 0.1,
            contrast: 1.2,
            saturation: 0.9,
            temperature: 4000.0,
            tint: 0.25,
            highlights: -0.3,
            shadows: 0.4,
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        }
    );
    assert_eq!(
        effect.details(),
        "b 0.1 · c 1.2 · s 0.9 · temp 4000 K · tint 0.25 · hi -0.3 · sh 0.4"
    );
    assert_eq!(
        Effect::chain(std::slice::from_ref(&effect), (0, 0)),
        "colortemperature=temperature=4000,\
         eq=brightness=0.1:contrast=1.2:saturation=0.9,\
         colorbalance=gs=-0.25:gm=-0.25:gh=-0.25:pl=1,\
         colorbalance=rs=0.4:gs=0.4:bs=0.4:rh=-0.3:gh=-0.3:bh=-0.3"
    );
    for (spec, message) in [
        (
            "effect eq --clip 1 --temperature 999",
            "eq temperature must be 1000–40000",
        ),
        (
            "effect eq --clip 1 --temperature 40001",
            "eq temperature must be 1000–40000",
        ),
        ("effect eq --clip 1 --tint 1.1", "eq tint must be -1–1"),
        (
            "effect eq --clip 1 --highlights -1.1",
            "eq highlights must be -1–1",
        ),
        (
            "effect eq --clip 1 --shadows 1.1",
            "eq shadows must be -1–1",
        ),
    ] {
        let err = parse(spec, &defaults()).unwrap_err().to_string();
        assert!(err.contains(message), "{spec}: {err}");
    }
}
