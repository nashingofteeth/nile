use super::*;

#[test]
fn crop_origin_omits_zero_and_round_trips_exactly() {
    let crop = |origin| Effect::Crop {
        x: 10.0,
        y: 0.0,
        w: 50.0,
        h: 50.0,
        keys: vec![CropKey::of(
            Seconds::from_integer(1),
            10.0,
            0.0,
            50.0,
            50.0,
            Ease::Linear,
        )],
        origin,
    };
    let zero = serde_json::to_string(&crop(Seconds::from_integer(0))).unwrap();
    assert!(!zero.contains("origin"), "the default stays absent: {zero}");
    let moved = crop(Seconds::new(3, 2));
    let json = serde_json::to_string(&moved).unwrap();
    assert!(json.contains("\"3/2\""), "the origin is exact: {json}");
    assert_eq!(
        serde_json::from_str::<Effect>(&json).unwrap(),
        moved,
        "the origin round-trips"
    );

    // A head extension moves the authored origin before zero; the signed
    // serde path must accept the exact negative fraction.
    let extended = crop(-Seconds::new(3, 2));
    let json = serde_json::to_string(&extended).unwrap();
    assert!(
        json.contains("\"-3/2\""),
        "the negative origin is exact: {json}"
    );
    assert_eq!(
        serde_json::from_str::<Effect>(&json).unwrap(),
        extended,
        "a negative origin round-trips"
    );
}

#[test]
fn a_crop_key_ease_is_optional_and_round_trips() {
    let key = |ease| CropKey::of(Seconds::from_integer(1), 0.0, 0.0, 100.0, 100.0, ease);
    let smooth = key(Ease::Smoothstep);
    let json = serde_json::to_string(&smooth).unwrap();
    assert!(json.contains("\"ease\":\"smoothstep\""), "{json}");
    assert_eq!(
        serde_json::from_str::<CropKey>(&json).unwrap(),
        smooth,
        "the ease round-trips"
    );

    let linear = key(Ease::Linear);
    let json = serde_json::to_string(&linear).unwrap();
    assert!(!json.contains("ease"), "the default stays absent: {json}");
    let old: CropKey =
        serde_json::from_str(r#"{"at":"1/1","x":0.0,"y":0.0,"w":100.0,"h":100.0}"#).unwrap();
    assert_eq!(old.ease, Ease::Linear, "an old key reads as linear");
}

#[test]
fn a_crop_origin_beyond_the_timeline_limit_is_rejected() {
    let limit = Seconds::from_integer(MAX_TIMELINE_SECONDS);
    for origin in [
        limit + Seconds::from_integer(1),
        -limit - Seconds::from_integer(1),
    ] {
        let effect = Effect::Crop {
            x: 10.0,
            y: 0.0,
            w: 50.0,
            h: 50.0,
            keys: vec![CropKey::of(
                Seconds::from_integer(1),
                10.0,
                0.0,
                50.0,
                50.0,
                Ease::Linear,
            )],
            origin,
        };
        assert_eq!(
            effect.validation_error(),
            Some("effect parameter is out of range"),
            "origin {origin} would overflow origin + duration"
        );
    }
}

#[test]
fn non_finite_effect_parameters_are_rejected() {
    let mut t = Timeline::new();
    let mut c = match clip(1, 2) {
        Segment::Clip(c) => c,
        _ => unreachable!(),
    };
    c.effects.push(Effect::Crop {
        x: 10.0,
        y: 0.0,
        w: f64::NAN,
        h: 100.0,
        keys: Vec::new(),
        origin: Seconds::from_integer(0),
    });
    t.tracks[0].segments.push(Segment::Clip(c));
    assert!(matches!(t.validate(), Err(TimelineError::Corrupt(_))));
}

#[test]
fn out_of_range_effect_parameters_report_the_range() {
    let mut t = Timeline::new();
    let mut c = match clip(1, 2) {
        Segment::Clip(c) => c,
        _ => unreachable!(),
    };
    // Finite, but the window runs past the picture.
    c.effects.push(Effect::Crop {
        x: 90.0,
        y: 0.0,
        w: 50.0,
        h: 100.0,
        keys: Vec::new(),
        origin: Seconds::from_integer(0),
    });
    t.tracks[0].segments.push(Segment::Clip(c));
    match t.validate() {
        Err(TimelineError::Corrupt(message)) => {
            assert!(message.contains("out of range"), "{message}");
        }
        other => panic!("expected a range refusal, got {other:?}"),
    }

    let mut t = Timeline::new();
    let mut c = match clip(1, 2) {
        Segment::Clip(c) => c,
        _ => unreachable!(),
    };
    c.effects.push(Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: f64::NAN,
        h: 100.0,
        keys: Vec::new(),
        origin: Seconds::from_integer(0),
    });
    t.tracks[0].segments.push(Segment::Clip(c));
    match t.validate() {
        Err(TimelineError::Corrupt(message)) => {
            assert!(message.contains("non-finite"), "{message}");
        }
        other => panic!("expected a finite refusal, got {other:?}"),
    }
}

#[test]
fn scale_offset_and_eq_enforce_their_model_bounds() {
    for valid in [
        Effect::scale(1.0, 1000.0),
        Effect::offset(-100.0, 100.0),
        Effect::eq(-1.0, -1000.0, 0.0),
        Effect::eq(1.0, 1000.0, 3.0),
    ] {
        assert_eq!(valid.validation_error(), None, "{valid:?}");
    }

    for (effect, reason) in [
        (
            Effect::scale(0.5, 100.0),
            "scale width/height must be 1..=1000",
        ),
        (
            Effect::scale(100.0, 0.5),
            "scale width/height must be 1..=1000",
        ),
        (
            Effect::scale(1001.0, 100.0),
            "scale width/height must be 1..=1000",
        ),
        (Effect::offset(101.0, 0.0), "offset x/y must be -100..=100"),
        (Effect::offset(0.0, -101.0), "offset x/y must be -100..=100"),
        (Effect::eq(2.0, 1.0, 1.0), "eq brightness must be -1..=1"),
        (Effect::eq(-2.0, 1.0, 1.0), "eq brightness must be -1..=1"),
        (
            Effect::eq(0.0, 1001.0, 1.0),
            "eq contrast must be -1000..=1000",
        ),
        (
            Effect::eq(0.0, -1001.0, 1.0),
            "eq contrast must be -1000..=1000",
        ),
        (Effect::eq(0.0, 1.0, 4.0), "eq saturation must be 0..=3"),
        (Effect::eq(0.0, 1.0, -1.0), "eq saturation must be 0..=3"),
    ] {
        assert_eq!(effect.validation_error(), Some(reason), "{effect:?}");
    }

    // The same bounds are enforced when a hand-edited timeline loads.
    let mut t = Timeline::new();
    let mut c = match clip(1, 2) {
        Segment::Clip(c) => c,
        _ => unreachable!(),
    };
    c.effects.push(Effect::eq(2.0, 1.0, 1.0));
    t.tracks[0].segments.push(Segment::Clip(c));
    match t.validate() {
        Err(TimelineError::Corrupt(message)) => {
            assert!(message.contains("eq brightness"), "{message}");
        }
        other => panic!("expected an eq range refusal, got {other:?}"),
    }
}

#[test]
fn eq_colour_controls_validate_emit_and_show_details() {
    let eq = |temperature, tint, highlights, shadows| Effect::Eq {
        brightness: 0.1,
        contrast: 1.0,
        saturation: 0.9,
        temperature,
        tint,
        highlights,
        shadows,
        keys: Vec::new(),
        origin: Seconds::from_integer(0),
    };
    let full = eq(4000.0, 0.25, -0.3, 0.4);
    assert_eq!(full.validation_error(), None);
    assert_eq!(
        full.details(),
        "b 0.1 · c 1 · s 0.9 · temp 4000 K · tint 0.25 · hi -0.3 · sh 0.4"
    );
    assert_eq!(
        Effect::chain(std::slice::from_ref(&full), (0, 0)),
        "colortemperature=temperature=4000,\
         eq=brightness=0.1:contrast=1:saturation=0.9,\
         colorbalance=gs=-0.25:gm=-0.25:gh=-0.25:pl=1,\
         colorbalance=rs=0.4:gs=0.4:bs=0.4:rh=-0.3:gh=-0.3:bh=-0.3"
    );
    let neutral = Effect::eq(0.2, 1.2, 0.8);
    assert_eq!(
        Effect::chain(std::slice::from_ref(&neutral), (0, 0)),
        "eq=brightness=0.2:contrast=1.2:saturation=0.8",
        "neutral colour controls emit no extra filters"
    );
    assert_eq!(neutral.details(), "b 0.2 · c 1.2 · s 0.8");

    for (effect, reason) in [
        (
            eq(999.0, 0.0, 0.0, 0.0),
            "eq temperature must be 1000..=40000",
        ),
        (
            eq(40001.0, 0.0, 0.0, 0.0),
            "eq temperature must be 1000..=40000",
        ),
        (eq(6500.0, 1.1, 0.0, 0.0), "eq tint must be -1..=1"),
        (eq(6500.0, -1.1, 0.0, 0.0), "eq tint must be -1..=1"),
        (eq(6500.0, 0.0, 1.1, 0.0), "eq highlights must be -1..=1"),
        (eq(6500.0, 0.0, -1.1, 0.0), "eq highlights must be -1..=1"),
        (eq(6500.0, 0.0, 0.0, 1.1), "eq shadows must be -1..=1"),
        (eq(6500.0, 0.0, 0.0, -1.1), "eq shadows must be -1..=1"),
    ] {
        assert_eq!(effect.validation_error(), Some(reason), "{effect:?}");
    }

    let keyed = |params: crate::timeline::EqParams| Effect::Eq {
        brightness: 0.0,
        contrast: 1.0,
        saturation: 1.0,
        temperature: 6500.0,
        tint: 0.0,
        highlights: 0.0,
        shadows: 0.0,
        keys: vec![crate::timeline::EqKey::new(
            Seconds::from_integer(1),
            Ease::Linear,
            params,
        )],
        origin: Seconds::from_integer(0),
    };
    for (params, reason) in [
        (
            crate::timeline::EqParams {
                temperature: 999.0,
                ..Default::default()
            },
            "eq temperature must be 1000..=40000",
        ),
        (
            crate::timeline::EqParams {
                tint: 1.5,
                ..Default::default()
            },
            "eq tint must be -1..=1",
        ),
        (
            crate::timeline::EqParams {
                highlights: -1.5,
                ..Default::default()
            },
            "eq highlights must be -1..=1",
        ),
        (
            crate::timeline::EqParams {
                shadows: 0.5,
                temperature: f64::NAN,
                ..Default::default()
            },
            "effect parameter is non-finite",
        ),
    ] {
        assert_eq!(keyed(params).validation_error(), Some(reason), "{params:?}");
    }
}

#[test]
fn a_lut_path_survives_the_option_and_graph_parsers() {
    let chain = |path: &str| Effect::chain(&[Effect::lut(path.into())], (0, 0));
    // `:` splits the option list, so the option parser needs a backslash
    // even though the graph is quoted; `,` is graph-level only.
    assert_eq!(
        chain("/luts/a,b:c.cube"),
        "lut3d=file='/luts/a,b\\:c.cube'",
        "a colon is escaped for the option parser, a comma by the quotes"
    );
    // A quote needs both levels: `\'` for the option parser, then `'\''`
    // for the graph.
    assert_eq!(
        chain("/luts/it's.cube"),
        r"lut3d=file='/luts/it\'\''s.cube'",
        "a quote is escaped at both levels"
    );
    // The option parser reads `\` as an escape even inside the quotes:
    // one literal backslash reaches it as two, and a trailing one must
    // not eat the closing quote.
    assert_eq!(
        chain(r"C:\luts\film.cube"),
        r"lut3d=file='C\:\\luts\\film.cube'",
        "a backslash is doubled and the drive colon escaped"
    );
    assert_eq!(
        chain(r"C:\luts\"),
        r"lut3d=file='C\:\\luts\\'",
        "a trailing backslash cannot escape the quote"
    );
}

// The geometry a check reads and the filters the exporter renders are the
// same tracker: the final `pad` must place the picture exactly where
// `visible`/`project` say it is.
#[test]
fn effect_geometry_agrees_with_the_chain_it_renders() {
    let effects = vec![
        Effect::Crop {
            x: 10.0,
            y: 10.0,
            w: 80.0,
            h: 80.0,
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        },
        Effect::scale(50.0, 50.0),
        Effect::offset(10.0, 0.0),
    ];
    let canvas = (1920, 1080);
    let geometry = Effect::geometry(&effects, canvas);
    assert_eq!(geometry.visible(), (710, 324, 768, 432));
    // The crop's source rect (10..90% each axis) lands on that same box.
    assert_eq!(
        geometry.project(0.1, 0.1, 0.8, 0.8),
        (710.0, 324.0, 768.0, 432.0)
    );
    assert!(geometry.changes_picture());
    let chain = Effect::chain(&effects, canvas);
    assert!(
        chain.ends_with("pad=1920:1080:710:324:color=black@0"),
        "the export pads the visible box it reports: {chain}"
    );
}

#[test]
fn chain_exact_pins_scale_threads_for_keyed_passes() {
    let effects = [Effect::scale(50.0, 50.0)];
    let canvas = (1920, 1080);
    let chain = Effect::chain(&effects, canvas);
    assert!(chain.contains("scale=960:540,"), "{chain}");
    assert!(!chain.contains("threads=1"), "{chain}");
    let exact = Effect::chain_exact(&effects, canvas);
    assert!(exact.contains("scale=960:540:threads=1"), "{exact}");

    let matte = [Effect::image_matte("m.png".into())];
    let matte_chain = Effect::chain(&matte, canvas);
    assert!(matte_chain.contains("scale=1920:1080,"), "{matte_chain}");
    assert!(!matte_chain.contains("threads=1"), "{matte_chain}");
    let matte_exact = Effect::chain_exact(&matte, canvas);
    assert!(
        matte_exact.contains("scale=1920:1080:threads=1,"),
        "{matte_exact}"
    );
}

#[test]
fn keyed_crop_geometry_is_only_its_static_base() {
    // `Effect::geometry` models the static chain; `Effect::chain` itself
    // does not refuse keys (the exporter's `effect_chain` does). Pin that
    // so a caller cannot mistake the static base for the keyed window.
    let effects = vec![Effect::Crop {
        x: 10.0,
        y: 10.0,
        w: 80.0,
        h: 80.0,
        keys: vec![CropKey::of(
            Seconds::from_integer(0),
            0.0,
            0.0,
            100.0,
            100.0,
            Ease::Linear,
        )],
        origin: Seconds::from_integer(0),
    }];
    let geometry = Effect::geometry(&effects, (1920, 1080));
    assert_eq!(geometry.visible(), (192, 108, 1536, 864));
    assert!(geometry.changes_picture());
}

#[test]
fn no_op_geometry_stays_identity() {
    let canvas = (1920, 1080);
    for effects in [
        Vec::new(),
        vec![Effect::scale(100.0, 100.0)],
        vec![Effect::Crop {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        }],
    ] {
        let geometry = Effect::geometry(&effects, canvas);
        assert_eq!(geometry.visible(), (0, 0, 1920, 1080));
        assert!(!geometry.changes_picture(), "{effects:?}");
        assert_eq!(
            geometry.project(0.25, 0.5, 0.5, 0.5),
            (480.0, 540.0, 960.0, 540.0)
        );
    }
}

#[test]
fn zoom_and_offset_clip_the_visible_box_to_the_canvas() {
    let canvas = (1920, 1080);
    // A 200% centre zoom keeps the full canvas but maps the source wider
    // than it: the picture is cut on both sides.
    let zoom = Effect::geometry(&[Effect::scale(200.0, 200.0)], canvas);
    assert_eq!(zoom.visible(), (0, 0, 1920, 1080));
    assert!(zoom.changes_picture());
    assert_eq!(
        zoom.project(0.0, 0.0, 1.0, 1.0),
        (-960.0, -540.0, 3840.0, 2160.0)
    );

    let off = Effect::geometry(&[Effect::offset(100.0, 0.0)], canvas);
    assert!(off.is_empty());
    assert!(off.changes_picture());
}

#[test]
fn validation_rejects_an_empty_lut_path() {
    let lut = |path: &str, key_path: Option<&str>| Effect::Lut {
        path: path.into(),
        keys: key_path
            .map(|p| {
                vec![Keyframe::new(
                    Seconds::from_integer(1),
                    Ease::Linear,
                    LutParams { path: p.into() },
                )]
            })
            .unwrap_or_default(),
        origin: Seconds::from_integer(0),
    };
    for bad in [
        lut("", None),
        lut(" \t", Some("/luts/ok.cube")),
        lut("/luts/ok.cube", Some("  ")),
    ] {
        assert_eq!(
            bad.validation_error(),
            Some("lut path must not be empty"),
            "{bad:?}"
        );
    }
    assert_eq!(
        lut("/luts/a.cube", Some("/luts/b.cube")).validation_error(),
        None
    );
}

#[test]
fn a_matte_is_clamped_serialized_and_emits_a_soft_alpha_mask() {
    let effect = Effect::Matte {
        x: 10.0,
        y: 20.0,
        w: 50.0,
        h: 60.0,
        feather: 25.0,
        keys: vec![MatteKey::new(
            Seconds::from_integer(1),
            Ease::Linear,
            MatteParams {
                x: 5.0,
                y: 10.0,
                w: 80.0,
                h: 70.0,
                feather: 0.0,
            },
        )],
        origin: Seconds::new(1, 2),
    };
    assert_eq!(effect.validation_error(), None);
    assert!(effect.is_keyed());
    assert!(effect.details().contains("50×60 @ 10,20"));
    assert!(effect.details().contains("feather 25%"));

    let json = serde_json::to_string(&effect).unwrap();
    assert!(json.contains("\"Matte\""), "{json}");
    assert_eq!(serde_json::from_str::<Effect>(&json).unwrap(), effect);

    let chain = Effect::chain(&[Effect::matte(10.0, 20.0, 50.0, 60.0, 25.0)], (200, 100));
    assert!(
        chain.starts_with("format=yuva420p,geq=lum='lum(X,Y)':cb='cb(X,Y)':cr='cr(X,Y)':a="),
        "the matte preserves YUV planes and sets alpha only: {chain}"
    );
    assert!(chain.contains("alpha(X,Y)*clip((1-sqrt("), "{chain}");
    assert!(!chain.contains("pow("), "avoid slow pow(): {chain}");
    assert!(Effect::masks(&[effect], (200, 100)));

    let hard = Effect::chain(&[Effect::matte(0.0, 0.0, 100.0, 100.0, 0.0)], (200, 100));
    assert!(hard.contains("if(lte("), "{hard}");
    assert!(hard.contains("alpha(X,Y)"), "{hard}");
    assert!(
        !hard.contains("sqrt("),
        "hard feather compares squared distance: {hard}"
    );

    for bad in [
        Effect::matte(-1.0, 0.0, 50.0, 50.0, 0.0),
        Effect::matte(60.0, 0.0, 50.0, 50.0, 0.0),
        Effect::matte(0.0, 0.0, 0.0, 50.0, 0.0),
        Effect::matte(0.0, 0.0, 50.0, 50.0, -1.0),
        Effect::matte(0.0, 0.0, 50.0, 50.0, 101.0),
        Effect::Matte {
            x: 0.0,
            y: 0.0,
            w: 50.0,
            h: 50.0,
            feather: 10.0,
            keys: vec![MatteKey::new(
                Seconds::from_integer(1),
                Ease::Linear,
                MatteParams {
                    x: 0.0,
                    y: 0.0,
                    w: 50.0,
                    h: 50.0,
                    feather: 120.0,
                },
            )],
            origin: Seconds::from_integer(0),
        },
    ] {
        assert!(bad.validation_error().is_some(), "{bad:?}");
    }
}

#[test]
fn a_keyed_matte_interpolates_window_and_feather() {
    let effect = Effect::Matte {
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
                    x: 20.0,
                    y: 10.0,
                    w: 60.0,
                    h: 80.0,
                    feather: 0.0,
                },
            ),
            MatteKey::new(
                Seconds::from_integer(2),
                Ease::Linear,
                MatteParams {
                    x: 40.0,
                    y: 20.0,
                    w: 40.0,
                    h: 50.0,
                    feather: 80.0,
                },
            ),
        ],
        origin: Seconds::from_integer(0),
    };
    let ResolvedEffect::Matte(mid) = effect.at(Seconds::new(3, 2)) else {
        panic!("matte")
    };
    assert_eq!(
        (mid.x, mid.y, mid.w, mid.h, mid.feather),
        (30.0, 15.0, 50.0, 65.0, 40.0)
    );
}

#[test]
fn matte_params_validation_rejects_non_finite_snapshots() {
    let ok = MatteParams {
        x: 10.0,
        y: 10.0,
        w: 50.0,
        h: 50.0,
        feather: 10.0,
    };
    assert_eq!(ok.validation_error(), None);
    for bad in [
        MatteParams { x: f64::NAN, ..ok },
        MatteParams {
            y: f64::INFINITY,
            ..ok
        },
        MatteParams { w: f64::NAN, ..ok },
        MatteParams {
            h: f64::NEG_INFINITY,
            ..ok
        },
        MatteParams {
            feather: f64::NAN,
            ..ok
        },
    ] {
        assert_eq!(
            bad.validation_error(),
            Some("effect parameter is non-finite"),
            "{bad:?}"
        );
    }
}

#[test]
fn matte_mask_is_tracked_separately_from_opaque_geometry() {
    // A matte leaves the opaque box alone but tracks its analytic ellipse for
    // CV checks; an image matte cannot be read by the pure model.
    let effects = vec![Effect::matte(0.0, 0.0, 50.0, 50.0, 0.0)];
    let geometry = Effect::geometry(&effects, (320, 240));
    assert_eq!(geometry.visible(), (0, 0, 320, 240));
    assert!(!geometry.changes_picture());
    assert!(geometry.has_mask());
    assert!(!geometry.has_unmodeled_mask());
    assert_eq!(geometry.ellipse_scaled(1), Some((80.0, 60.0, 80.0, 60.0)));
    assert!(Effect::masks(&effects, (320, 240)));

    let image = Effect::geometry(&[Effect::image_matte("m.png".into())], (320, 240));
    assert!(image.has_mask());
    assert!(image.has_unmodeled_mask());
    assert_eq!(image.ellipse_scaled(1), None);
}

#[test]
fn an_image_matte_is_a_discrete_validated_alpha_subgraph() {
    let effect = Effect::ImageMatte {
        path: "/masks/a,b:c.png".into(),
        channel: crate::timeline::ImageMatteChannel::Luma,
        invert: false,
        keys: vec![ImageMatteKey::new(
            Seconds::from_integer(1),
            Ease::Linear,
            ImageMatteParams {
                path: "/masks/new.png".into(),
                channel: crate::timeline::ImageMatteChannel::Alpha,
                invert: true,
            },
        )],
        origin: Seconds::new(1, 2),
    };
    assert_eq!(effect.validation_error(), None);
    assert_eq!(effect.kind(), "image-matte");
    assert!(effect.details().contains("a,b:c.png · 1 key(s)"));
    let json = serde_json::to_string(&effect).unwrap();
    assert!(json.contains("\"ImageMatte\""), "{json}");
    assert_eq!(serde_json::from_str::<Effect>(&json).unwrap(), effect);

    // Discrete hold: before the key the base holds, at/after it the key path.
    let ResolvedEffect::ImageMatte(before) = effect.at(Seconds::from_integer(0)) else {
        panic!("image matte")
    };
    assert_eq!(before.path, "/masks/a,b:c.png");
    assert_eq!(before.channel, crate::timeline::ImageMatteChannel::Luma);
    assert!(!before.invert);
    let ResolvedEffect::ImageMatte(after) = effect.at(Seconds::from_integer(1)) else {
        panic!("image matte")
    };
    assert_eq!(after.path, "/masks/new.png");
    assert_eq!(after.channel, crate::timeline::ImageMatteChannel::Alpha);
    assert!(after.invert);

    let chain = Effect::chain_tagged(
        &[Effect::image_matte("/masks/it's.png".into())],
        (320, 240),
        "v0",
    );
    assert!(
        chain.starts_with("format=yuva420p[v0_im0_pre];\n"),
        "{chain}"
    );
    assert!(
        chain.contains("movie=filename='/masks/it\\'\\''s.png'[v0_im0_raw]"),
        "{chain}"
    );
    let relative = Effect::chain_tagged(&[Effect::image_matte("a:b.png".into())], (320, 240), "v0");
    assert!(
        relative.contains("movie=filename='./a\\:b.png'[v0_im0_raw]"),
        "a relative colon mask must be forced local: {relative}"
    );
    assert!(
        chain.contains("[v0_im0_raw]format=gray,scale=320:240,setpts=PTS-STARTPTS[v0_im0_mask]"),
        "{chain}"
    );
    assert!(
        chain.contains("[v0_im0_pre]split=2[v0_im0_base][v0_im0_alpha_src]"),
        "{chain}"
    );
    assert!(
        chain.contains("[v0_im0_alpha][v0_im0_mask]blend=all_mode=multiply[v0_im0_combined]"),
        "{chain}"
    );
    assert!(
        chain.ends_with("[v0_im0_base][v0_im0_combined]alphamerge"),
        "{chain}"
    );
    let alpha = Effect::image_matte_with(
        "/masks/m.png".into(),
        crate::timeline::ImageMatteChannel::Alpha,
        true,
    );
    assert!(alpha.details().contains("m.png · alpha · invert"));
    let chain = Effect::chain_tagged(&[alpha], (320, 240), "v0");
    assert!(
        chain.contains(
            "[v0_im0_raw]format=rgba,alphaextract,scale=320:240,negate,setpts=PTS-STARTPTS[v0_im0_mask]"
        ),
        "{chain}"
    );
    assert!(Effect::masks(
        &[Effect::image_matte("m.png".into())],
        (320, 240)
    ));

    for bad in [
        Effect::image_matte("   ".into()),
        Effect::ImageMatte {
            path: "m.png".into(),
            channel: crate::timeline::ImageMatteChannel::Luma,
            invert: false,
            keys: vec![ImageMatteKey::new(
                Seconds::from_integer(1),
                Ease::Linear,
                ImageMatteParams::new(""),
            )],
            origin: Seconds::from_integer(0),
        },
    ] {
        assert_eq!(
            bad.validation_error(),
            Some("image matte path must not be empty"),
            "{bad:?}"
        );
    }
}

#[test]
fn an_image_matte_keeps_protocol_and_nested_paths() {
    // Mirror nle-ffmpeg's path policy: a first component with a colon but no
    // real URL scheme (or file:/pipe: escape) gets `./`; everything else keeps
    // its exact spelling. Colons are escaped for ffmpeg's filter option parser.
    for (path, expected) in [
        ("https://host/m.png", "https\\://host/m.png"),
        ("rtmp://host/m.png", "rtmp\\://host/m.png"),
        ("file:/masks/m.png", "file\\:/masks/m.png"),
        ("pipe:3", "pipe\\:3"),
        ("ab:cd.png", "./ab\\:cd.png"),
        ("./ab:cd.png", "./ab\\:cd.png"),
        ("/abs/m:a.png", "/abs/m\\:a.png"),
        ("../m:a.png", "../m\\:a.png"),
        ("files:m.png", "./files\\:m.png"),
        ("sub/m.png", "sub/m.png"),
        ("sub/a:b.png", "sub/a\\:b.png"),
    ] {
        let chain = Effect::chain_tagged(&[Effect::image_matte(path.into())], (320, 240), "v0");
        let needle = format!("movie=filename='{expected}'[v0_im0_raw]");
        assert!(chain.contains(&needle), "{path}: {chain}");
    }
}
