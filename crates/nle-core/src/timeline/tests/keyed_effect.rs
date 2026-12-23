//! Generalized keyframes: every effect kind resolves statically or from its
//! own key list, honoring origin; validation covers every key and the times.

use super::*;
use crate::timeline::{
    CropWindow, Ease, Effect, EqKey, EqParams, Keyframe, LutKey, LutParams, OffsetKey,
    OffsetParams, ResolvedEffect, ScaleKey, ScaleParams,
};

fn key<P>(at: i64, ease: Ease, params: P) -> Keyframe<P> {
    Keyframe::new(Seconds::from_integer(at), ease, params)
}

#[test]
fn static_effects_resolve_to_their_fields() {
    let effects = [
        Effect::crop(10.0, 20.0, 30.0, 40.0),
        Effect::scale(50.0, 60.0),
        Effect::offset(-25.0, 75.0),
        Effect::eq(0.2, 1.1, 0.8),
        Effect::lut("/luts/warm.cube".into()),
    ];
    let resolved = Effect::resolved_stack(&effects, Seconds::new(7, 2));
    assert_eq!(resolved.len(), 5);
    assert_eq!(
        resolved[0],
        ResolvedEffect::Crop(CropWindow {
            x: 10.0,
            y: 20.0,
            w: 30.0,
            h: 40.0
        })
    );
    assert_eq!(
        resolved[1],
        ResolvedEffect::Scale(ScaleParams { w: 50.0, h: 60.0 })
    );
    assert_eq!(
        resolved[2],
        ResolvedEffect::Offset(OffsetParams { x: -25.0, y: 75.0 })
    );
    assert_eq!(
        resolved[3],
        ResolvedEffect::Eq(EqParams {
            brightness: 0.2,
            contrast: 1.1,
            saturation: 0.8,
            temperature: 6500.0,
            tint: 0.0,
            highlights: 0.0,
            shadows: 0.0,
        })
    );
    assert_eq!(
        resolved[4],
        ResolvedEffect::Lut(LutParams {
            path: "/luts/warm.cube".into()
        })
    );
    assert_eq!(resolved[0].kind(), "crop");
    assert_eq!(resolved[4].to_effect(), effects[4]);
}

#[test]
fn every_kind_resolves_its_keys_with_linear_and_smoothstep_ease() {
    let ease = Ease::Smoothstep;
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
    // Each case: effect, expected at 0.25 (linear head ramp), at key 1, at
    // 1.25 (quarter into the smoothstep ramp, shaped 0.15625), after key 2.
    let cases: Vec<Effect> = vec![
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
                        y: 20.0,
                        w: 80.0,
                        h: 90.0,
                    },
                ),
                key(
                    2,
                    ease,
                    CropWindow {
                        x: 50.0,
                        y: 60.0,
                        w: 40.0,
                        h: 50.0,
                    },
                ),
            ],
            origin: Seconds::from_integer(0),
        },
        Effect::Scale {
            w: 100.0,
            h: 100.0,
            keys: vec![
                key(1, Ease::Linear, ScaleParams { w: 80.0, h: 60.0 }),
                key(2, ease, ScaleParams { w: 40.0, h: 20.0 }),
            ],
            origin: Seconds::from_integer(0),
        },
        Effect::Offset {
            x: 0.0,
            y: 0.0,
            keys: vec![
                key(1, Ease::Linear, OffsetParams { x: 20.0, y: -40.0 }),
                key(2, ease, OffsetParams { x: 100.0, y: 0.0 }),
            ],
            origin: Seconds::from_integer(0),
        },
        Effect::Eq {
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            keys: vec![
                key(
                    1,
                    Ease::Linear,
                    EqParams {
                        brightness: 0.2,
                        contrast: 1.4,
                        saturation: 0.6,
                        temperature: 6500.0,
                        tint: 0.0,
                        highlights: 0.0,
                        shadows: 0.0,
                    },
                ),
                key(
                    2,
                    ease,
                    EqParams {
                        brightness: -0.2,
                        contrast: 2.0,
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
        },
    ];
    for effect in &cases {
        let ResolvedEffect::Crop(q) = effect.at(Seconds::new(1, 4)) else {
            if let ResolvedEffect::Scale(s) = effect.at(Seconds::new(1, 4)) {
                assert!(near(s.w, 95.0) && near(s.h, 90.0), "{s:?}");
            } else if let ResolvedEffect::Offset(o) = effect.at(Seconds::new(1, 4)) {
                assert!(near(o.x, 5.0) && near(o.y, -10.0), "{o:?}");
            } else if let ResolvedEffect::Eq(e) = effect.at(Seconds::new(1, 4)) {
                assert!(near(e.brightness, 0.05), "{e:?}");
                assert!(near(e.contrast, 1.1), "{e:?}");
                assert!(near(e.saturation, 0.9), "{e:?}");
            }
            let _ = effect.at(Seconds::from_integer(1));
            let mid = effect.at(Seconds::new(5, 4));
            match effect {
                Effect::Scale { .. } => {
                    let ResolvedEffect::Scale(s) = mid else {
                        panic!()
                    };
                    assert!(near(s.w, 73.75) && near(s.h, 53.75), "{s:?}");
                }
                Effect::Offset { .. } => {
                    let ResolvedEffect::Offset(o) = mid else {
                        panic!()
                    };
                    assert!(near(o.x, 32.5) && near(o.y, -33.75), "{o:?}");
                }
                Effect::Eq { .. } => {
                    let ResolvedEffect::Eq(e) = mid else { panic!() };
                    assert!(near(e.brightness, 0.1375), "{e:?}");
                    assert!(near(e.contrast, 1.49375), "{e:?}");
                    assert!(near(e.saturation, 0.5375), "{e:?}");
                }
                _ => unreachable!(),
            }
            let after = effect.at(Seconds::from_integer(3));
            match effect {
                Effect::Scale { .. } => {
                    assert_eq!(
                        after,
                        ResolvedEffect::Scale(ScaleParams { w: 40.0, h: 20.0 })
                    );
                }
                Effect::Offset { .. } => {
                    assert_eq!(
                        after,
                        ResolvedEffect::Offset(OffsetParams { x: 100.0, y: 0.0 })
                    );
                }
                Effect::Eq { .. } => {
                    assert_eq!(
                        after,
                        ResolvedEffect::Eq(EqParams {
                            brightness: -0.2,
                            contrast: 2.0,
                            saturation: 0.2,
                            temperature: 6500.0,
                            tint: 0.0,
                            highlights: 0.0,
                            shadows: 0.0,
                        })
                    );
                }
                _ => unreachable!(),
            }
            continue;
        };
        assert!(near(q.x, 2.5) && near(q.y, 5.0), "{q:?}");
        assert!(near(q.w, 95.0) && near(q.h, 97.5), "{q:?}");
        let ResolvedEffect::Crop(at_key) = effect.at(Seconds::from_integer(1)) else {
            panic!()
        };
        assert!(
            near(at_key.x, 10.0)
                && near(at_key.y, 20.0)
                && near(at_key.w, 80.0)
                && near(at_key.h, 90.0),
            "{at_key:?}"
        );
        let ResolvedEffect::Crop(mid) = effect.at(Seconds::new(5, 4)) else {
            panic!()
        };
        assert!(
            near(mid.x, 16.25) && near(mid.y, 26.25) && near(mid.w, 73.75) && near(mid.h, 83.75),
            "{mid:?}"
        );
        assert_eq!(
            effect.at(Seconds::from_integer(3)),
            ResolvedEffect::Crop(CropWindow {
                x: 50.0,
                y: 60.0,
                w: 40.0,
                h: 50.0
            })
        );
        let _ = near;
    }
}

#[test]
fn origin_shifts_the_authored_line_and_a_head_hold_keeps_the_base() {
    let effect = Effect::eq(0.1, 1.0, 1.0);
    let keyed = match effect {
        Effect::Eq {
            brightness,
            contrast,
            saturation,
            ..
        } => Effect::Eq {
            brightness,
            contrast,
            saturation,
            keys: vec![key(
                1,
                Ease::Linear,
                EqParams {
                    brightness: 0.9,
                    contrast: 1.0,
                    saturation: 1.0,
                    temperature: 6500.0,
                    tint: 0.0,
                    highlights: 0.0,
                    shadows: 0.0,
                },
            )],
            origin: Seconds::new(-1, 2),
            temperature: 6500.0,
            tint: 0.0,
            highlights: 0.0,
            shadows: 0.0,
        },
        other => unreachable!("{other:?}"),
    };
    // Authored head is at local 0.5 (origin -0.5): local 0 is in the head hold.
    assert_eq!(
        keyed.at(Seconds::from_integer(0)),
        ResolvedEffect::Eq(EqParams {
            brightness: 0.1,
            contrast: 1.0,
            saturation: 1.0,
            temperature: 6500.0,
            tint: 0.0,
            highlights: 0.0,
            shadows: 0.0,
        })
    );
    // The authored line runs from local 0.5 (authored 0) to local 1.5
    // (authored 1); local 0.75 is authored 0.25, a quarter of the ramp.
    let mid = keyed.at(Seconds::new(3, 4));
    let ResolvedEffect::Eq(params) = mid else {
        panic!("eq");
    };
    assert!((params.brightness - 0.3).abs() < 1e-9, "{params:?}");
    // After the key the last snapshot holds.
    assert_eq!(
        keyed.at(Seconds::from_integer(2)),
        ResolvedEffect::Eq(EqParams {
            brightness: 0.9,
            contrast: 1.0,
            saturation: 1.0,
            temperature: 6500.0,
            tint: 0.0,
            highlights: 0.0,
            shadows: 0.0,
        })
    );
    assert_eq!(keyed.origin(), Seconds::new(-1, 2));
}

#[test]
fn eq_colour_controls_interpolate_and_preserve_through_conversion() {
    use crate::action::EffectKeyParams;
    let effect = Effect::Eq {
        brightness: 0.0,
        contrast: 1.0,
        saturation: 1.0,
        temperature: 6500.0,
        tint: 0.0,
        highlights: 0.0,
        shadows: 0.0,
        keys: vec![
            key(
                1,
                Ease::Linear,
                EqParams {
                    brightness: 0.2,
                    contrast: 1.0,
                    saturation: 1.0,
                    temperature: 4000.0,
                    tint: -0.8,
                    highlights: 0.4,
                    shadows: -0.4,
                },
            ),
            key(
                2,
                Ease::Smoothstep,
                EqParams {
                    brightness: 0.2,
                    contrast: 1.0,
                    saturation: 1.0,
                    temperature: 8000.0,
                    tint: 0.8,
                    highlights: -0.4,
                    shadows: 0.4,
                },
            ),
        ],
        origin: Seconds::from_integer(0),
    };
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
    let ResolvedEffect::Eq(mid) = effect.at(Seconds::new(5, 4)) else {
        panic!("eq midpoint");
    };
    assert!(near(mid.temperature, 4000.0 + 4000.0 * 0.15625), "{mid:?}");
    assert!(near(mid.tint, -0.8 + 1.6 * 0.15625), "{mid:?}");
    assert!(near(mid.highlights, 0.4 - 0.8 * 0.15625), "{mid:?}");
    assert!(near(mid.shadows, -0.4 + 0.8 * 0.15625), "{mid:?}");

    let resolved = ResolvedEffect::Eq(mid);
    let Effect::Eq {
        temperature,
        tint,
        highlights,
        shadows,
        ..
    } = resolved.to_effect()
    else {
        panic!("resolved eq lowers to eq");
    };
    assert!(near(temperature, mid.temperature));
    assert!(near(tint, mid.tint));
    assert!(near(highlights, mid.highlights));
    assert!(near(shadows, mid.shadows));

    let base = Effect::Eq {
        brightness: 0.1,
        contrast: 1.2,
        saturation: 0.9,
        temperature: 5000.0,
        tint: 0.3,
        highlights: -0.4,
        shadows: 0.5,
        keys: Vec::new(),
        origin: Seconds::from_integer(0),
    };
    assert_eq!(
        EffectKeyParams::from_effect(&base),
        EffectKeyParams::Eq {
            brightness: 0.1,
            contrast: 1.2,
            saturation: 0.9,
            temperature: 5000.0,
            tint: 0.3,
            highlights: -0.4,
            shadows: 0.5,
        }
    );
    assert_eq!(
        EffectKeyParams::from_resolved(&resolved),
        EffectKeyParams::Eq {
            brightness: mid.brightness,
            contrast: mid.contrast,
            saturation: mid.saturation,
            temperature: mid.temperature,
            tint: mid.tint,
            highlights: mid.highlights,
            shadows: mid.shadows,
        }
    );
}

#[test]
fn lut_keys_are_discrete_and_hold_the_latest_path() {
    let effect = Effect::Lut {
        path: "/luts/a.cube".into(),
        keys: vec![
            Keyframe::new(
                Seconds::from_integer(1),
                Ease::Linear,
                LutParams {
                    path: "/luts/b.cube".into(),
                },
            ),
            Keyframe::new(
                Seconds::from_integer(2),
                Ease::Smoothstep,
                LutParams {
                    path: "/luts/c.cube".into(),
                },
            ),
        ],
        origin: Seconds::from_integer(0),
    };
    let path = |t: i64| match effect.at(Seconds::from_integer(t)) {
        ResolvedEffect::Lut(l) => l.path,
        other => panic!("{other:?}"),
    };
    assert_eq!(path(0), "/luts/a.cube");
    assert_eq!(path(1), "/luts/b.cube");
    assert_eq!(path(1), "/luts/b.cube");
    assert_eq!(path(2), "/luts/c.cube");
    assert_eq!(path(5), "/luts/c.cube");
}

#[test]
fn validation_checks_every_kind_key_and_origin() {
    // Valid keyed effects of every kind pass.
    let valid = [
        Effect::Crop {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
            keys: vec![key(
                1,
                Ease::Linear,
                CropWindow {
                    x: 10.0,
                    y: 10.0,
                    w: 50.0,
                    h: 50.0,
                },
            )],
            origin: Seconds::new(-1, 2),
        },
        Effect::Scale {
            w: 100.0,
            h: 100.0,
            keys: vec![key(1, Ease::Linear, ScaleParams { w: 50.0, h: 50.0 })],
            origin: Seconds::from_integer(0),
        },
        Effect::Offset {
            x: 0.0,
            y: 0.0,
            keys: vec![key(1, Ease::Linear, OffsetParams { x: 25.0, y: -25.0 })],
            origin: Seconds::from_integer(0),
        },
        Effect::Eq {
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            keys: vec![key(
                1,
                Ease::Linear,
                EqParams {
                    brightness: 0.5,
                    contrast: 2.0,
                    saturation: 0.5,
                    temperature: 6500.0,
                    tint: 0.0,
                    highlights: 0.0,
                    shadows: 0.0,
                },
            )],
            origin: Seconds::from_integer(0),
            temperature: 6500.0,
            tint: 0.0,
            highlights: 0.0,
            shadows: 0.0,
        },
        Effect::Lut {
            path: "/luts/a.cube".into(),
            keys: vec![key(
                1,
                Ease::Linear,
                LutParams {
                    path: "/luts/b.cube".into(),
                },
            )],
            origin: Seconds::from_integer(0),
        },
    ];
    for effect in &valid {
        assert_eq!(effect.validation_error(), None, "{effect:?}");
        assert!(effect.is_keyed());
        assert!(effect.is_valid());
    }

    // Out-of-range key parameters refuse by kind, including crop keys and
    // an invalid key after a valid first one.
    let bad = [
        Effect::Crop {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
            keys: vec![key(
                1,
                Ease::Linear,
                CropWindow {
                    x: 90.0,
                    y: 0.0,
                    w: 20.0,
                    h: 100.0,
                },
            )],
            origin: Seconds::from_integer(0),
        },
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
                        w: 50.0,
                        h: 50.0,
                    },
                ),
                key(
                    2,
                    Ease::Linear,
                    CropWindow {
                        x: 10.0,
                        y: 10.0,
                        w: 0.0,
                        h: 50.0,
                    },
                ),
            ],
            origin: Seconds::from_integer(0),
        },
        Effect::Scale {
            w: 100.0,
            h: 100.0,
            keys: vec![
                key(1, Ease::Linear, ScaleParams { w: 50.0, h: 50.0 }),
                key(2, Ease::Linear, ScaleParams { w: 50.0, h: 0.5 }),
            ],
            origin: Seconds::from_integer(0),
        },
        Effect::Offset {
            x: 0.0,
            y: 0.0,
            keys: vec![
                key(1, Ease::Linear, OffsetParams { x: 0.0, y: 0.0 }),
                key(2, Ease::Linear, OffsetParams { x: 0.0, y: 101.0 }),
            ],
            origin: Seconds::from_integer(0),
        },
        Effect::Eq {
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            keys: vec![
                key(
                    1,
                    Ease::Linear,
                    EqParams {
                        brightness: 0.0,
                        contrast: 1.0,
                        saturation: 1.0,
                        temperature: 6500.0,
                        tint: 0.0,
                        highlights: 0.0,
                        shadows: 0.0,
                    },
                ),
                key(
                    2,
                    Ease::Linear,
                    EqParams {
                        brightness: 0.0,
                        contrast: 1.0,
                        saturation: 4.0,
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
        },
        Effect::Scale {
            w: 100.0,
            h: 100.0,
            keys: vec![key(1, Ease::Linear, ScaleParams { w: 0.5, h: 100.0 })],
            origin: Seconds::from_integer(0),
        },
        Effect::Offset {
            x: 0.0,
            y: 0.0,
            keys: vec![key(1, Ease::Linear, OffsetParams { x: 101.0, y: 0.0 })],
            origin: Seconds::from_integer(0),
        },
        Effect::Eq {
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            keys: vec![key(
                1,
                Ease::Linear,
                EqParams {
                    brightness: 0.0,
                    contrast: 1.0,
                    saturation: 4.0,
                    temperature: 6500.0,
                    tint: 0.0,
                    highlights: 0.0,
                    shadows: 0.0,
                },
            )],
            origin: Seconds::from_integer(0),
            temperature: 6500.0,
            tint: 0.0,
            highlights: 0.0,
            shadows: 0.0,
        },
        Effect::Lut {
            path: "/luts/a.cube".into(),
            keys: vec![key(
                -1,
                Ease::Linear,
                LutParams {
                    path: "/luts/b.cube".into(),
                },
            )],
            origin: Seconds::from_integer(0),
        },
    ];
    for effect in &bad {
        assert!(effect.validation_error().is_some(), "{effect:?}");
    }
    // Non-increasing key times and out-of-bound origins refuse.
    let dup = Effect::Eq {
        brightness: 0.0,
        contrast: 1.0,
        saturation: 1.0,
        keys: vec![
            key(
                1,
                Ease::Linear,
                EqParams {
                    brightness: 0.0,
                    contrast: 1.37,
                    saturation: 1.0,
                    temperature: 6500.0,
                    tint: 0.0,
                    highlights: 0.0,
                    shadows: 0.0,
                },
            ),
            key(
                1,
                Ease::Linear,
                EqParams {
                    brightness: 0.0,
                    contrast: 1.37,
                    saturation: 1.0,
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
    assert!(dup.validation_error().is_some());
    let far = Effect::Scale {
        w: 100.0,
        h: 100.0,
        keys: Vec::new(),
        origin: Seconds::from_integer(crate::timeline::MAX_TIMELINE_SECONDS + 1),
    };
    assert!(far.validation_error().is_some());
}

#[test]
fn keyed_effect_json_flattens_params_and_reads_the_legacy_flat_crop_key() {
    let eq = Effect::Eq {
        brightness: 0.0,
        contrast: 1.0,
        saturation: 1.0,
        keys: vec![key(
            1,
            Ease::Smoothstep,
            EqParams {
                brightness: 0.25,
                contrast: 1.5,
                saturation: 0.75,
                temperature: 4000.0,
                tint: 0.25,
                highlights: -0.3,
                shadows: 0.4,
            },
        )],
        origin: Seconds::new(1, 2),
        temperature: 5000.0,
        tint: -0.2,
        highlights: 0.1,
        shadows: -0.3,
    };
    let json = serde_json::to_value(&eq).expect("json");
    let k = &json["Eq"]["keys"][0];
    assert_eq!(k["at"], "1/1");
    assert_eq!(k["ease"], "smoothstep");
    assert_eq!(k["brightness"], 0.25);
    assert_eq!(k["contrast"], 1.5);
    assert_eq!(k["temperature"], 4000.0);
    assert_eq!(k["tint"], 0.25);
    assert_eq!(k["highlights"], -0.3);
    assert_eq!(k["shadows"], 0.4);
    assert!(k.get("params").is_none(), "params flatten: {k}");
    assert_eq!(json["Eq"]["temperature"], 5000.0);
    assert_eq!(json["Eq"]["tint"], -0.2);
    assert_eq!(json["Eq"]["highlights"], 0.1);
    assert_eq!(json["Eq"]["shadows"], -0.3);
    let back: Effect = serde_json::from_value(json).expect("round-trip");
    assert_eq!(back, eq);

    // A legacy flat crop key (at/x/y/w/h/ease) is the same generic shape.
    let old = serde_json::json!({
        "at": "3/2",
        "ease": "linear",
        "x": 10.0,
        "y": 20.0,
        "w": 50.0,
        "h": 60.0
    });
    let parsed: Keyframe<CropWindow> = serde_json::from_value(old).expect("legacy key");
    assert_eq!(parsed.at, Seconds::new(3, 2));
    assert_eq!(
        (parsed.x, parsed.y, parsed.w, parsed.h),
        (10.0, 20.0, 50.0, 60.0)
    );

    // Static effects omit keys and origin.
    let static_scale = serde_json::to_string(&Effect::scale(80.0, 80.0)).unwrap();
    assert_eq!(static_scale, r#"{"Scale":{"w":80.0,"h":80.0}}"#);
    // The aliases stay the same generic type.
    let _: ScaleKey = key(1, Ease::Linear, ScaleParams { w: 1.0, h: 1.0 });
    let _: OffsetKey = key(1, Ease::Linear, OffsetParams { x: 0.0, y: 0.0 });
    let _: EqKey = key(
        1,
        Ease::Linear,
        EqParams {
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            temperature: 6500.0,
            tint: 0.0,
            highlights: 0.0,
            shadows: 0.0,
        },
    );
    let _: LutKey = key(1, Ease::Linear, LutParams { path: "x".into() });
}

#[test]
fn validation_rejects_an_empty_lut_path() {
    let empty_base = Effect::Lut {
        path: String::new(),
        keys: Vec::new(),
        origin: Seconds::from_integer(0),
    };
    assert_eq!(
        empty_base.validation_error(),
        Some("lut path must not be empty")
    );
    let blank_base = Effect::Lut {
        path: " \t".into(),
        keys: vec![key(
            1,
            Ease::Linear,
            LutParams {
                path: "/luts/ok.cube".into(),
            },
        )],
        origin: Seconds::from_integer(0),
    };
    assert_eq!(
        blank_base.validation_error(),
        Some("lut path must not be empty")
    );
    let blank_key = Effect::Lut {
        path: "/luts/ok.cube".into(),
        keys: vec![key(1, Ease::Linear, LutParams { path: "  ".into() })],
        origin: Seconds::from_integer(0),
    };
    assert_eq!(
        blank_key.validation_error(),
        Some("lut path must not be empty")
    );
    let ok = Effect::Lut {
        path: "/luts/a.cube".into(),
        keys: vec![key(
            1,
            Ease::Linear,
            LutParams {
                path: "/luts/b.cube".into(),
            },
        )],
        origin: Seconds::from_integer(0),
    };
    assert_eq!(ok.validation_error(), None);
}
