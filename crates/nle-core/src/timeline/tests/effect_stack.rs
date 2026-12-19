//! The generalized keyed-effect stack: one pure resolution helper and the clip
//! edits that keep every effect's keys anchored to the same source frames.

use super::*;
use crate::timeline::{
    CropWindow, Ease, Effect, EqKey, EqParams, Keyframe, LutKey, LutParams, OffsetKey,
    OffsetParams, ResolvedEffect, ScaleParams,
};

fn key<P>(at: i64, ease: Ease, params: P) -> Keyframe<P> {
    Keyframe::new(Seconds::from_integer(at), ease, params)
}

fn all_kinds_keyed(origin: Seconds) -> Vec<Effect> {
    vec![
        Effect::Crop {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
            keys: vec![
                key(
                    1,
                    Ease::Linear,
                    CropWindow {
                        x: 10.0,
                        y: 10.0,
                        w: 80.0,
                        h: 80.0,
                    },
                ),
                key(
                    2,
                    Ease::Smoothstep,
                    CropWindow {
                        x: 20.0,
                        y: 20.0,
                        w: 60.0,
                        h: 60.0,
                    },
                ),
            ],
            origin,
        },
        Effect::Scale {
            w: 100.0,
            h: 100.0,
            keys: vec![
                Keyframe::new(
                    Seconds::from_integer(1),
                    Ease::Linear,
                    ScaleParams { w: 80.0, h: 80.0 },
                ),
                Keyframe::new(
                    Seconds::from_integer(2),
                    Ease::Smoothstep,
                    ScaleParams { w: 60.0, h: 60.0 },
                ),
            ],
            origin,
        },
        Effect::Offset {
            x: 0.0,
            y: 0.0,
            keys: vec![
                OffsetKey::new(
                    Seconds::from_integer(1),
                    Ease::Linear,
                    OffsetParams { x: 10.0, y: 0.0 },
                ),
                OffsetKey::new(
                    Seconds::from_integer(2),
                    Ease::Smoothstep,
                    OffsetParams { x: 20.0, y: 0.0 },
                ),
            ],
            origin,
        },
        Effect::Eq {
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            keys: vec![
                EqKey::new(
                    Seconds::from_integer(1),
                    Ease::Linear,
                    EqParams {
                        brightness: 0.2,
                        contrast: 1.0,
                        saturation: 1.0,
                        temperature: 6500.0,
                        tint: 0.0,
                        highlights: 0.0,
                        shadows: 0.0,
                    },
                ),
                EqKey::new(
                    Seconds::from_integer(2),
                    Ease::Smoothstep,
                    EqParams {
                        brightness: 0.4,
                        contrast: 1.0,
                        saturation: 1.0,
                        temperature: 6500.0,
                        tint: 0.0,
                        highlights: 0.0,
                        shadows: 0.0,
                    },
                ),
            ],
            origin,
            temperature: 6500.0,
            tint: 0.0,
            highlights: 0.0,
            shadows: 0.0,
        },
        Effect::Lut {
            path: "/luts/a.cube".into(),
            keys: vec![
                LutKey::new(
                    Seconds::from_integer(1),
                    Ease::Linear,
                    LutParams {
                        path: "/luts/b.cube".into(),
                    },
                ),
                LutKey::new(
                    Seconds::from_integer(2),
                    Ease::Smoothstep,
                    LutParams {
                        path: "/luts/c.cube".into(),
                    },
                ),
            ],
            origin,
        },
        // A static effect beside the keyed ones must stay static (origin 0,
        // no synthetic keys).
        Effect::scale(90.0, 90.0),
    ]
}

fn clip_with(effects: Vec<Effect>) -> Clip {
    Clip {
        id: 1,
        asset: 1,
        asset_in: Seconds::from_integer(1),
        asset_out: Seconds::from_integer(5),
        speed: Seconds::from_integer(1),
        effects,
    }
}

fn key_times(effect: &Effect) -> Vec<Seconds> {
    match effect {
        Effect::Crop { keys, .. } => keys.iter().map(|k| k.at).collect(),
        Effect::Scale { keys, .. } => keys.iter().map(|k| k.at).collect(),
        Effect::Offset { keys, .. } => keys.iter().map(|k| k.at).collect(),
        Effect::Eq { keys, .. } => keys.iter().map(|k| k.at).collect(),
        Effect::Lut { keys, .. } => keys.iter().map(|k| k.at).collect(),
    }
}

#[test]
fn linear_and_smoothstep_shape_between_keys() {
    let effect = Effect::Eq {
        brightness: 0.0,
        contrast: 1.0,
        saturation: 1.0,
        keys: vec![
            EqKey::new(
                Seconds::from_integer(1),
                Ease::Linear,
                EqParams {
                    brightness: 0.2,
                    contrast: 1.0,
                    saturation: 1.0,
                    temperature: 6500.0,
                    tint: 0.0,
                    highlights: 0.0,
                    shadows: 0.0,
                },
            ),
            EqKey::new(
                Seconds::from_integer(2),
                Ease::Smoothstep,
                EqParams {
                    brightness: 0.2,
                    contrast: 1.0,
                    saturation: 0.2,
                    temperature: 6500.0,
                    tint: 0.0,
                    highlights: 0.0,
                    shadows: 0.0,
                },
            ),
        ],
        origin: Seconds::from_integer(0),
        temperature: 6500.0,
        tint: 0.0,
        highlights: 0.0,
        shadows: 0.0,
    };
    // Local 1.25: quarter of the key1->key2 span. Smoothstep shapes 0.25 to
    // 0.25^2 * (3 - 0.5) = 0.15625; brightness holds 0.2, saturation ramps.
    let ResolvedEffect::Eq(mid) = effect.at(Seconds::new(5, 4)) else {
        panic!("eq");
    };
    assert!((mid.brightness - 0.2).abs() < 1e-9, "{mid:?}");
    let want = 1.0 + (0.2 - 1.0) * 0.15625;
    assert!((mid.saturation - want).abs() < 1e-9, "{mid:?} want {want}");
    // Linear head ramp (base -> first key) uses the destination key's ease.
    let ResolvedEffect::Eq(head) = effect.at(Seconds::new(1, 2)) else {
        panic!("eq");
    };
    assert!((head.brightness - 0.1).abs() < 1e-9, "{head:?}");
}

#[test]
fn split_and_trim_keep_each_effect_keys_anchored() {
    let origin = Seconds::new(1, 2);
    let clip = clip_with(all_kinds_keyed(origin));
    let left = clip.split_left_at(Seconds::from_integer(2));
    for effect in &left.effects {
        if effect.is_keyed() {
            assert_eq!(effect.origin(), origin, "left keeps its origin: {effect:?}");
            assert_eq!(
                key_times(effect),
                vec![Seconds::from_integer(1), Seconds::from_integer(2)]
            );
        } else {
            assert_eq!(
                effect.origin(),
                Seconds::from_integer(0),
                "static stays static"
            );
        }
    }
    // The right half advances every keyed effect's origin by the cut; the
    // keys themselves are untouched so both halves sample the same line.
    let right = clip.split_right_at(Seconds::from_integer(2));
    for (effect, was) in right.effects.iter().zip(&clip.effects) {
        assert_eq!(
            key_times(effect),
            key_times(was),
            "keys untouched: {effect:?}"
        );
        if was.is_keyed() {
            assert_eq!(
                effect.origin(),
                Seconds::new(5, 2),
                "origin advances by the cut: {effect:?}"
            );
        } else {
            assert_eq!(
                effect.origin(),
                Seconds::from_integer(0),
                "static stays static"
            );
        }
    }
    // A trim-in moves the origin like a split; a head extend shrinks it and
    // `rebase_crop_to_head` moves an authored line back onto the visible head
    // without changing visible key times.
    let mut trimmed = clip.clone();
    trimmed.rebase_crop_keys(Seconds::new(1, 4));
    for effect in &trimmed.effects {
        if effect.is_keyed() {
            assert_eq!(effect.origin(), Seconds::new(3, 4));
        }
    }
    let mut extended = clip.clone();
    extended.rebase_crop_keys(Seconds::new(-3, 4));
    for effect in &extended.effects {
        if effect.is_keyed() {
            assert_eq!(effect.origin(), Seconds::new(-1, 4));
            let mut rebased = effect.clone();
            assert!(rebased.rebase_crop_to_head());
            assert_eq!(rebased.origin(), Seconds::from_integer(0));
            assert_eq!(
                key_times(&rebased),
                vec![Seconds::new(5, 4), Seconds::new(9, 4)],
                "keys shift by -origin; visible key times (at - origin) stay"
            );
        }
    }
}

#[test]
fn retime_scales_each_effect_keys_and_origin() {
    let clip = clip_with(all_kinds_keyed(Seconds::new(1, 4)));
    // Retime from source 1..5 at 1x to a head-shifted 2x: new asset_in 0.5.
    let mut retimed = clip.clone();
    retimed.asset_in = Seconds::new(1, 2);
    retimed.speed = Seconds::from_integer(2);
    retimed.retime_crop_keys(Seconds::from_integer(1), Seconds::from_integer(1));
    // key at local 1 -> source 1 + 1 = 2 -> new offset (2 - 0.5) / 2 = 0.75.
    // key at local 2 -> source 3 -> (3 - 0.5) / 2 = 1.25.
    // origin 0.25 -> source 1.25 -> (1.25 - 0.5) / 2 = 0.375.
    for effect in &retimed.effects {
        if effect.is_keyed() {
            assert_eq!(
                key_times(effect),
                vec![Seconds::new(3, 4), Seconds::new(5, 4)],
                "{effect:?}"
            );
            assert_eq!(effect.origin(), Seconds::new(3, 8), "{effect:?}");
        } else {
            assert_eq!(effect.origin(), Seconds::from_integer(0));
            assert!(!effect.is_keyed());
        }
    }
    // The pure duration scale path halves every key and origin (static stays 0).
    let mut scaled = clip.clone();
    scaled.scale_crop_keys(Seconds::new(1, 2));
    for effect in &scaled.effects {
        if effect.is_keyed() {
            assert_eq!(
                key_times(effect),
                vec![Seconds::new(1, 2), Seconds::from_integer(1)],
                "{effect:?}"
            );
            assert_eq!(effect.origin(), Seconds::new(1, 8));
        } else {
            assert_eq!(effect.origin(), Seconds::from_integer(0));
        }
    }
}

#[test]
fn eq_colour_controls_survive_origin_retime_and_scale() {
    let params = EqParams {
        brightness: 0.1,
        contrast: 1.1,
        saturation: 0.8,
        temperature: 4000.0,
        tint: 0.3,
        highlights: 0.4,
        shadows: -0.5,
    };
    let mut effect = Effect::Eq {
        brightness: 0.0,
        contrast: 1.0,
        saturation: 1.0,
        temperature: 6500.0,
        tint: 0.0,
        highlights: 0.0,
        shadows: 0.0,
        keys: vec![key(1, Ease::Linear, params), key(2, Ease::Linear, params)],
        origin: Seconds::new(1, 4),
    };
    effect.shift_origin_if_keyed(Seconds::new(1, 2));
    assert_eq!(effect.origin(), Seconds::new(3, 4));
    effect.retime_keys(
        Seconds::from_integer(0),
        Seconds::from_integer(1),
        Seconds::new(1, 2),
        Seconds::from_integer(2),
    );
    assert_eq!(effect.origin(), Seconds::new(1, 8));
    assert_eq!(
        key_times(&effect),
        vec![Seconds::new(1, 4), Seconds::new(3, 4)]
    );
    effect.scale_keys(Seconds::new(1, 2));
    assert_eq!(effect.origin(), Seconds::new(1, 16));
    assert_eq!(
        key_times(&effect),
        vec![Seconds::new(1, 8), Seconds::new(3, 8)]
    );
    let Effect::Eq { keys, .. } = &effect else {
        panic!("eq");
    };
    assert!(keys.iter().all(|k| k.params == params));
}

#[test]
fn resolved_stack_keeps_stack_order_and_honors_each_origin() {
    let effects = vec![
        Effect::scale(100.0, 100.0),
        Effect::Eq {
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            keys: vec![EqKey::new(
                Seconds::from_integer(1),
                Ease::Linear,
                EqParams {
                    brightness: 0.5,
                    contrast: 1.0,
                    saturation: 1.0,
                    temperature: 6500.0,
                    tint: 0.0,
                    highlights: 0.0,
                    shadows: 0.0,
                },
            )],
            origin: Seconds::new(1, 2),
            temperature: 6500.0,
            tint: 0.0,
            highlights: 0.0,
            shadows: 0.0,
        },
        Effect::Lut {
            path: "/luts/a.cube".into(),
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        },
    ];
    let resolved = Effect::resolved_stack(&effects, Seconds::new(1, 4));
    let kinds: Vec<&str> = resolved.iter().map(ResolvedEffect::kind).collect();
    assert_eq!(kinds, vec!["scale", "eq", "lut"]);
    // Eq: local 0.25 + origin 0.5 = authored 0.75 -> 75% of the 0..1 ramp.
    let ResolvedEffect::Eq(eq) = &resolved[1] else {
        panic!("eq");
    };
    assert!((eq.brightness - 0.375).abs() < 1e-9, "{eq:?}");
    assert_eq!(
        resolved[0],
        ResolvedEffect::Scale(ScaleParams { w: 100.0, h: 100.0 })
    );
    assert_eq!(
        resolved[2],
        ResolvedEffect::Lut(LutParams {
            path: "/luts/a.cube".into()
        })
    );
}
