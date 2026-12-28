//! Image-matte OTIO lossy-kind coverage.

use super::*;
use crate::timeline::ImageMatteParams;

#[test]
fn image_matte_is_reported_as_a_lossy_effect() {
    assert_eq!(
        effect_lossy(&Effect::image_matte("mask.png".into())),
        LossyKind::Effect {
            kind: "image-matte",
            keyed: false,
        }
    );
    let keyed = Effect::ImageMatte {
        path: "a.png".into(),
        channel: crate::timeline::ImageMatteChannel::Luma,
        invert: false,
        keys: vec![Keyframe::new(
            Seconds::from_integer(1),
            Ease::Linear,
            ImageMatteParams::new("b.png"),
        )],
        origin: Seconds::from_integer(0),
    };
    assert_eq!(
        effect_lossy(&keyed),
        LossyKind::Effect {
            kind: "image-matte",
            keyed: true,
        }
    );
}
