//! The generalized keyed-effect stack: one pure resolution helper and the clip
//! edits that keep every effect's keys anchored to the same source frames.

use super::*;
use crate::edit::EditError;
use crate::timeline::{
    CropWindow, Ease, Effect, EqKey, EqParams, ImageMatteKey, ImageMatteParams, Keyframe, LutKey,
    LutParams, MatteKey, MatteParams, OffsetKey, OffsetParams, ResolvedEffect, ScaleParams,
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
        Effect::Matte {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
            feather: 10.0,
            keys: vec![
                MatteKey::new(
                    Seconds::from_integer(1),
                    Ease::Linear,
                    MatteParams {
                        x: 10.0,
                        y: 10.0,
                        w: 80.0,
                        h: 80.0,
                        feather: 20.0,
                    },
                ),
                MatteKey::new(
                    Seconds::from_integer(2),
                    Ease::Smoothstep,
                    MatteParams {
                        x: 20.0,
                        y: 20.0,
                        w: 60.0,
                        h: 60.0,
                        feather: 0.0,
                    },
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
        Effect::ImageMatte {
            path: "/masks/a.png".into(),
            channel: crate::timeline::ImageMatteChannel::Luma,
            invert: false,
            keys: vec![
                ImageMatteKey::new(
                    Seconds::from_integer(1),
                    Ease::Linear,
                    ImageMatteParams::new("/masks/b.png"),
                ),
                ImageMatteKey::new(
                    Seconds::from_integer(2),
                    Ease::Smoothstep,
                    ImageMatteParams::new("/masks/c.png"),
                ),
            ],
            origin,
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
        link: None,
    }
}

fn key_times(effect: &Effect) -> Vec<Seconds> {
    match effect {
        Effect::Crop { keys, .. } => keys.iter().map(|k| k.at).collect(),
        Effect::Scale { keys, .. } => keys.iter().map(|k| k.at).collect(),
        Effect::Offset { keys, .. } => keys.iter().map(|k| k.at).collect(),
        Effect::Matte { keys, .. } => keys.iter().map(|k| k.at).collect(),
        Effect::ImageMatte { keys, .. } => keys.iter().map(|k| k.at).collect(),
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
    let left = clip.split_left_at(Seconds::from_integer(2)).unwrap();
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
    let right = clip.split_right_at(Seconds::from_integer(2)).unwrap();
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
    trimmed.rebase_crop_keys(Seconds::new(1, 4)).unwrap();
    for effect in &trimmed.effects {
        if effect.is_keyed() {
            assert_eq!(effect.origin(), Seconds::new(3, 4));
        }
    }
    let mut extended = clip.clone();
    extended.rebase_crop_keys(Seconds::new(-3, 4)).unwrap();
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
    retimed
        .retime_crop_keys(Seconds::from_integer(1), Seconds::from_integer(1))
        .unwrap();
    // visible local time (at - origin): key1 0.75 -> source 1.75 -> new
    // visible 0.625; key2 1.75 -> source 2.75 -> new visible 1.125. The new
    // origin is (1 + 0.25 - 0.5) / 2 = 0.375, so keys are 1.0 and 1.5.
    for effect in &retimed.effects {
        if effect.is_keyed() {
            assert_eq!(
                key_times(effect),
                vec![Seconds::from_integer(1), Seconds::new(3, 2)],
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
    scaled.scale_crop_keys(Seconds::new(1, 2)).unwrap();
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
fn retime_keeps_key_source_frame_when_asset_in_moves() {
    for (origin, want_visible, want_origin) in [
        (
            Seconds::from_integer(0),
            Seconds::new(3, 4),
            Seconds::new(1, 4),
        ),
        (Seconds::new(1, 4), Seconds::new(5, 8), Seconds::new(3, 8)),
    ] {
        let mut effect = Effect::Crop {
            x: 0.0,
            y: 0.0,
            w: 50.0,
            h: 50.0,
            keys: vec![CropKey::of(
                Seconds::from_integer(1),
                0.0,
                0.0,
                50.0,
                50.0,
                Ease::Linear,
            )],
            origin,
        };
        let old_visible = Seconds::from_integer(1) - origin;
        let old_source = crate::timeline::source_time(
            Seconds::from_integer(1),
            Seconds::from_integer(1),
            old_visible,
        );
        effect
            .retime_keys(
                Seconds::from_integer(1),
                Seconds::from_integer(1),
                Seconds::new(1, 2),
                Seconds::from_integer(2),
            )
            .unwrap();
        let new_origin = effect.origin();
        let key_at = key_times(&effect)[0];
        let new_visible = key_at - new_origin;
        assert_eq!(new_origin, want_origin);
        assert_eq!(new_visible, want_visible);
        assert_eq!(
            crate::timeline::source_time(Seconds::new(1, 2), Seconds::from_integer(2), new_visible),
            old_source,
            "the key stays on its source frame when asset_in moves"
        );
    }
}

#[test]
fn retime_keeps_keys_valid_when_asset_in_moves_later() {
    let mut effect = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 50.0,
        h: 50.0,
        keys: vec![CropKey::of(
            Seconds::from_integer(1),
            0.0,
            0.0,
            50.0,
            50.0,
            Ease::Linear,
        )],
        origin: Seconds::from_integer(0),
    };
    effect
        .retime_keys(
            Seconds::from_integer(1),
            Seconds::from_integer(1),
            Seconds::from_integer(2),
            Seconds::from_integer(2),
        )
        .unwrap();
    let origin = effect.origin();
    let key_at = key_times(&effect)[0];
    assert!(key_at >= Seconds::from_integer(0));
    assert_eq!(key_at - origin, Seconds::from_integer(0));
    assert_eq!(key_at, origin);
    assert_eq!(
        crate::timeline::source_time(
            Seconds::from_integer(2),
            Seconds::from_integer(2),
            key_at - origin
        ),
        Seconds::from_integer(2),
        "key stays on source frame 2"
    );
    assert_eq!(effect.validation_error(), None);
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
    effect.shift_origin_if_keyed(Seconds::new(1, 2)).unwrap();
    assert_eq!(effect.origin(), Seconds::new(3, 4));
    effect
        .retime_keys(
            Seconds::from_integer(0),
            Seconds::from_integer(1),
            Seconds::new(1, 2),
            Seconds::from_integer(2),
        )
        .unwrap();
    assert_eq!(effect.origin(), Seconds::new(1, 8));
    assert_eq!(
        key_times(&effect),
        vec![Seconds::from_integer(0), Seconds::new(1, 2)]
    );
    effect.scale_keys(Seconds::new(1, 2)).unwrap();
    assert_eq!(effect.origin(), Seconds::new(1, 16));
    assert_eq!(
        key_times(&effect),
        vec![Seconds::from_integer(0), Seconds::new(1, 4)]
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

#[test]
fn keyed_origin_and_retime_overflow_refuse_without_mutating() {
    let mut effect = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![CropKey::of(
            Seconds::from_integer(1),
            0.0,
            0.0,
            100.0,
            100.0,
            Ease::Linear,
        )],
        origin: Seconds::new(1, i64::MAX),
    };
    let before = effect.clone();
    assert!(matches!(
        effect.shift_origin_if_keyed(Seconds::new(1, 2)),
        Err(EditError::TooLong(_))
    ));
    assert_eq!(
        effect, before,
        "a refused origin shift leaves the effect intact"
    );

    let mut effect = Effect::Scale {
        w: 100.0,
        h: 100.0,
        keys: vec![Keyframe::new(
            Seconds::from_integer(10),
            Ease::Linear,
            ScaleParams { w: 50.0, h: 50.0 },
        )],
        origin: Seconds::from_integer(0),
    };
    let before = effect.clone();
    assert!(matches!(
        effect.retime_keys(
            Seconds::from_integer(0),
            Seconds::from_integer(5_000_000_000_000_000_000),
            Seconds::from_integer(0),
            Seconds::new(1, 2),
        ),
        Err(EditError::TooLong(_))
    ));
    assert_eq!(effect, before, "a refused retime leaves every key intact");

    let mut effect = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![CropKey::of(
            Seconds::from_integer(2),
            0.0,
            0.0,
            100.0,
            100.0,
            Ease::Linear,
        )],
        origin: Seconds::from_integer(0),
    };
    let before = effect.clone();
    assert!(matches!(
        effect.scale_keys(Seconds::from_integer(i64::MAX)),
        Err(EditError::TooLong(_))
    ));
    assert_eq!(effect, before, "a refused scale leaves every key intact");

    let limit = crate::timeline::MAX_TIMELINE_SECONDS;
    let mut effect = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![CropKey::of(
            Seconds::from_integer(1),
            0.0,
            0.0,
            100.0,
            100.0,
            Ease::Linear,
        )],
        origin: Seconds::from_integer(limit - 1),
    };
    let before = effect.clone();
    assert!(matches!(
        effect.shift_origin_if_keyed(Seconds::from_integer(2)),
        Err(EditError::TooLong(_))
    ));
    assert_eq!(effect, before, "an origin past the model limit refuses");
    assert!(matches!(
        effect.retime_keys(
            Seconds::from_integer(0),
            Seconds::from_integer(2),
            Seconds::from_integer(0),
            Seconds::from_integer(1),
        ),
        Err(EditError::TooLong(_))
    ));
    assert_eq!(
        effect, before,
        "a retimed origin past the model limit refuses"
    );
    assert!(matches!(
        effect.scale_keys(Seconds::from_integer(2)),
        Err(EditError::TooLong(_))
    ));
    assert_eq!(
        effect, before,
        "a scaled origin past the model limit refuses"
    );
}

#[test]
fn clip_keyed_operations_refuse_extreme_origin_overflow() {
    let keyed = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![CropKey::of(
            Seconds::from_integer(1),
            0.0,
            0.0,
            100.0,
            100.0,
            Ease::Linear,
        )],
        origin: Seconds::new(1, i64::MAX),
    };
    let clip = clip_with(vec![keyed.clone()]);
    assert!(matches!(
        clip.split_right_at(Seconds::from_integer(1)),
        Err(EditError::TooLong(_))
    ));
    let mut trimmed = clip.clone();
    assert!(matches!(
        trimmed.rebase_crop_keys(Seconds::from_integer(1)),
        Err(EditError::TooLong(_))
    ));
    assert_eq!(trimmed.effects, vec![keyed.clone()]);

    let mut retimed = clip.clone();
    retimed.speed = Seconds::new(1, 2);
    assert!(matches!(
        retimed.retime_crop_keys(
            Seconds::from_integer(0),
            Seconds::from_integer(5_000_000_000_000_000_000),
        ),
        Err(EditError::TooLong(_))
    ));
    assert_eq!(retimed.effects, vec![keyed]);
}
