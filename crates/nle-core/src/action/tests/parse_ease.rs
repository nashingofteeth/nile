//! Crop-keyframe easing in the shared `:cmd`/CLI grammar.

use super::*;

#[test]
fn a_crop_key_carries_an_optional_ease() {
    let key = |spec: &str| match parse(spec, &defaults()) {
        Ok(Action::CropKey { ease, .. }) => ease,
        other => panic!("{spec}: expected a crop key, got {other:?}"),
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
    // Easing a static crop has no destination key to shape.
    let msg = invalid("effect crop --clip 1 --ease smoothstep");
    assert!(msg.contains("--at"), "{msg}");
}
