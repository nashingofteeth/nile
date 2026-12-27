//! `effect image-matte` parsing, defaults and validation bounds.

use super::*;

#[test]
fn image_matte_parses_path_keys_and_refuses_empty() {
    let d = ParseDefaults::default();
    let Action::AddEffect { effect, .. } =
        parse("effect image-matte --clip 1 --path mask.png", &d).unwrap()
    else {
        panic!("expected an effect")
    };
    assert_eq!(effect, Effect::image_matte("mask.png".into()));
    let Action::EffectKey { params, .. } =
        parse("effect image-matte --clip 1 --at 1 --path next.png", &d).unwrap()
    else {
        panic!("expected a key")
    };
    assert_eq!(
        params,
        EffectKeyParams::ImageMatte {
            path: "next.png".into()
        }
    );
    for spec in [
        "effect image-matte --clip 1",
        "effect image-matte --clip 1 --path '   '",
        "effect image-matte --clip 1 --path mask.png --feather 10",
    ] {
        assert!(
            matches!(parse(spec, &d), Err(ParseError::Invalid(_))),
            "{spec:?} was accepted"
        );
    }
    // Both subtle matte kinds can coexist on one clip.
    let mut p = fixture();
    if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[1] {
        c.effects = vec![
            Effect::matte(0.0, 0.0, 100.0, 100.0, 10.0),
            Effect::image_matte("mask.png".into()),
        ];
    }
    assert!(p.validate().is_ok());
}
