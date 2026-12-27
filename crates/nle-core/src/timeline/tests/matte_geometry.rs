//! Matte mask tracking through the geometry stack.

use super::*;
use crate::timeline::{Ease, MatteKey, MatteParams};

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn ellipse(geometry: EffectGeometry) -> (f64, f64, f64, f64) {
    let ellipse = geometry.ellipse_scaled(1).expect("ellipse mask");
    assert!(!geometry.has_unmodeled_mask());
    ellipse
}

#[test]
fn matte_ellipse_matches_the_render_window_and_transforms_with_geometry() {
    // 25..75% each axis of 200x100: centre (100, 50), radii (50, 25).
    let base = Effect::geometry(&[Effect::matte(25.0, 25.0, 50.0, 50.0, 0.0)], (200, 100));
    let (cx, cy, rx, ry) = ellipse(base);
    assert!(near(cx, 100.0) && near(cy, 50.0) && near(rx, 50.0) && near(ry, 25.0));
    assert_eq!(base.visible(), (0, 0, 200, 100));

    // Scale 50% about the content centre: the ellipse shrinks with the map.
    let scaled = Effect::geometry(
        &[
            Effect::matte(25.0, 25.0, 50.0, 50.0, 0.0),
            Effect::scale(50.0, 50.0),
        ],
        (200, 100),
    );
    let (cx, cy, rx, ry) = ellipse(scaled);
    assert!(near(cx, 100.0) && near(cy, 50.0) && near(rx, 25.0) && near(ry, 12.5));
    assert_eq!(scaled.visible(), (50, 25, 100, 50));

    // Offset 10% right translates the ellipse with the picture.
    let shifted = Effect::geometry(
        &[
            Effect::matte(25.0, 25.0, 50.0, 50.0, 0.0),
            Effect::offset(10.0, 0.0),
        ],
        (200, 100),
    );
    let (cx, cy, rx, ry) = ellipse(shifted);
    assert!(near(cx, 120.0) && near(cy, 50.0) && near(rx, 50.0) && near(ry, 25.0));
    assert_eq!(shifted.visible(), (20, 0, 180, 100));

    // Matte after crop resolves against the cropped content box.
    let cropped = Effect::geometry(
        &[
            Effect::crop(50.0, 0.0, 50.0, 100.0),
            Effect::matte(0.0, 0.0, 100.0, 100.0, 0.0),
        ],
        (200, 100),
    );
    let (cx, cy, rx, ry) = ellipse(cropped);
    assert!(near(cx, 150.0) && near(cy, 50.0) && near(rx, 50.0) && near(ry, 50.0));
    assert_eq!(cropped.visible(), (100, 0, 100, 100));
}

#[test]
fn multiple_ellipses_are_marked_unmodeled() {
    let geometry = Effect::geometry(
        &[
            Effect::matte(0.0, 0.0, 50.0, 50.0, 0.0),
            Effect::matte(25.0, 25.0, 50.0, 50.0, 0.0),
        ],
        (200, 100),
    );
    assert!(geometry.has_mask());
    assert!(geometry.has_unmodeled_mask());
    assert_eq!(geometry.ellipse_scaled(1), Some((50.0, 25.0, 50.0, 25.0)));
}

#[test]
fn keyed_matte_resolves_through_the_geometry_stack() {
    let effect = Effect::Matte {
        x: 0.0,
        y: 0.0,
        w: 50.0,
        h: 50.0,
        feather: 0.0,
        keys: vec![MatteKey::new(
            Seconds::from_integer(2),
            Ease::Linear,
            MatteParams {
                x: 50.0,
                y: 50.0,
                w: 50.0,
                h: 50.0,
                feather: 0.0,
            },
        )],
        origin: Seconds::from_integer(0),
    };
    let at = |local| {
        let chain: Vec<Effect> = Effect::resolved_stack(std::slice::from_ref(&effect), local)
            .into_iter()
            .map(|resolved| resolved.to_effect())
            .collect();
        Effect::geometry(&chain, (200, 100))
    };
    let (cx, cy, rx, ry) = ellipse(at(Seconds::from_integer(0)));
    assert!(near(cx, 50.0) && near(cy, 25.0) && near(rx, 50.0) && near(ry, 25.0));
    let (cx, cy, rx, ry) = ellipse(at(Seconds::from_integer(1)));
    assert!(near(cx, 100.0) && near(cy, 50.0) && near(rx, 50.0) && near(ry, 25.0));
    let (cx, cy, rx, ry) = ellipse(at(Seconds::from_integer(3)));
    assert!(near(cx, 150.0) && near(cy, 75.0) && near(rx, 50.0) && near(ry, 25.0));
}
