//! Effect-keyframe easing in the shared `:cmd`/CLI grammar.

use super::*;

#[test]
fn an_effect_key_carries_an_optional_ease() {
    let key = |spec: &str| match parse(spec, &defaults()) {
        Ok(Action::EffectKey { ease, .. }) => ease,
        other => panic!("{spec}: expected an effect key, got {other:?}"),
    };
    let invalid = |spec: &str| match parse(spec, &defaults()) {
        Err(ParseError::Invalid(msg)) => msg,
        other => panic!("{spec:?} parsed as {other:?}"),
    };
    assert_eq!(
        key("effect crop --clip 1 --at 1 --x 10 --w 90"),
        crate::timeline::Ease::Linear,
        "the historical spelling stays linear"
    );
    assert_eq!(
        key("effect crop --clip 1 --at 1 --x 10 --w 90 --ease smoothstep"),
        crate::timeline::Ease::Smoothstep
    );
    assert_eq!(
        key("effect crop --clip 1 --at 1 --x 10 --w 90 --ease smooth"),
        crate::timeline::Ease::Smoothstep,
        "smooth is an alias"
    );
    let msg = invalid("effect crop --clip 1 --at 1 --ease wobbly");
    assert!(msg.contains("--ease"), "{msg}");
    // Easing a static effect has no destination key to shape.
    let msg = invalid("effect crop --clip 1 --ease smoothstep");
    assert!(msg.contains("--at"), "{msg}");
}

#[test]
fn every_effect_kind_parses_a_keyframe_snapshot() {
    let params = |spec: &str| match parse(spec, &defaults()) {
        Ok(Action::EffectKey { params, .. }) => params,
        other => panic!("{spec}: expected an effect key, got {other:?}"),
    };
    assert_eq!(
        params("effect crop --clip 1 --at 1 --x 10 --w 90"),
        EffectKeyParams::Crop {
            x: 10.0,
            y: 0.0,
            w: 90.0,
            h: 100.0,
        }
    );
    assert_eq!(
        params("effect scale --clip 1 --at 1 --w 50 --h 75"),
        EffectKeyParams::Scale { w: 50.0, h: 75.0 }
    );
    assert_eq!(
        params("effect offset --clip 1 --at 1 --x 10 --y -5"),
        EffectKeyParams::Offset { x: 10.0, y: -5.0 }
    );
    assert_eq!(
        params("effect eq --clip 1 --at 1 --brightness 0.5 --saturation 0.8"),
        EffectKeyParams::Eq {
            brightness: 0.5,
            contrast: 1.0,
            saturation: 0.8,
            temperature: 6500.0,
            tint: 0.0,
            highlights: 0.0,
            shadows: 0.0,
        }
    );
    assert_eq!(
        params(
            "effect eq --clip 1 --at 1 --temperature 4000 --tint 0.25 --highlights -0.3 --shadows 0.4"
        ),
        EffectKeyParams::Eq {
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            temperature: 4000.0,
            tint: 0.25,
            highlights: -0.3,
            shadows: 0.4,
        }
    );
    assert_eq!(
        params("effect lut --clip 1 --at 1 --path a.cube"),
        EffectKeyParams::Lut {
            path: "a.cube".into(),
        }
    );
    // A key still validates its kind's parameters at the grammar boundary.
    for spec in [
        "effect eq --clip 1 --at 1 --brightness 2",
        "effect scale --clip 1 --at 1 --w 0",
        "effect offset --clip 1 --at 1 --x 101",
        "effect lut --clip 1 --at 1 --path \"\"",
    ] {
        assert!(
            matches!(parse(spec, &defaults()), Err(ParseError::Invalid(_))),
            "{spec:?} was accepted"
        );
    }
}
