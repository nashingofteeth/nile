use super::*;

#[test]
fn crop_origin_omits_zero_and_round_trips_exactly() {
    let crop = |origin| Effect::Crop {
        x: 10.0,
        y: 0.0,
        w: 50.0,
        h: 50.0,
        keys: vec![CropKey {
            at: Seconds::from_integer(1),
            x: 10.0,
            y: 0.0,
            w: 50.0,
            h: 50.0,
            ease: Ease::Linear,
        }],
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
    let key = |ease| CropKey {
        at: Seconds::from_integer(1),
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        ease,
    };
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
            keys: vec![CropKey {
                at: Seconds::from_integer(1),
                x: 10.0,
                y: 0.0,
                w: 50.0,
                h: 50.0,
                ease: Ease::Linear,
            }],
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
        Effect::Scale { w: 1.0, h: 1000.0 },
        Effect::Offset {
            x: -100.0,
            y: 100.0,
        },
        Effect::Eq {
            brightness: -1.0,
            contrast: -1000.0,
            saturation: 0.0,
        },
        Effect::Eq {
            brightness: 1.0,
            contrast: 1000.0,
            saturation: 3.0,
        },
    ] {
        assert_eq!(valid.validation_error(), None, "{valid:?}");
    }

    for (effect, reason) in [
        (
            Effect::Scale { w: 0.5, h: 100.0 },
            "scale width/height must be 1..=1000",
        ),
        (
            Effect::Scale { w: 100.0, h: 0.5 },
            "scale width/height must be 1..=1000",
        ),
        (
            Effect::Scale {
                w: 1001.0,
                h: 100.0,
            },
            "scale width/height must be 1..=1000",
        ),
        (
            Effect::Offset { x: 101.0, y: 0.0 },
            "offset x/y must be -100..=100",
        ),
        (
            Effect::Offset { x: 0.0, y: -101.0 },
            "offset x/y must be -100..=100",
        ),
        (
            Effect::Eq {
                brightness: 2.0,
                contrast: 1.0,
                saturation: 1.0,
            },
            "eq brightness must be -1..=1",
        ),
        (
            Effect::Eq {
                brightness: -2.0,
                contrast: 1.0,
                saturation: 1.0,
            },
            "eq brightness must be -1..=1",
        ),
        (
            Effect::Eq {
                brightness: 0.0,
                contrast: 1001.0,
                saturation: 1.0,
            },
            "eq contrast must be -1000..=1000",
        ),
        (
            Effect::Eq {
                brightness: 0.0,
                contrast: -1001.0,
                saturation: 1.0,
            },
            "eq contrast must be -1000..=1000",
        ),
        (
            Effect::Eq {
                brightness: 0.0,
                contrast: 1.0,
                saturation: 4.0,
            },
            "eq saturation must be 0..=3",
        ),
        (
            Effect::Eq {
                brightness: 0.0,
                contrast: 1.0,
                saturation: -1.0,
            },
            "eq saturation must be 0..=3",
        ),
    ] {
        assert_eq!(effect.validation_error(), Some(reason), "{effect:?}");
    }

    // The same bounds are enforced when a hand-edited timeline loads.
    let mut t = Timeline::new();
    let mut c = match clip(1, 2) {
        Segment::Clip(c) => c,
        _ => unreachable!(),
    };
    c.effects.push(Effect::Eq {
        brightness: 2.0,
        contrast: 1.0,
        saturation: 1.0,
    });
    t.tracks[0].segments.push(Segment::Clip(c));
    match t.validate() {
        Err(TimelineError::Corrupt(message)) => {
            assert!(message.contains("eq brightness"), "{message}");
        }
        other => panic!("expected an eq range refusal, got {other:?}"),
    }
}

#[test]
fn a_lut_path_survives_the_option_and_graph_parsers() {
    let chain = |path: &str| Effect::chain(&[Effect::Lut { path: path.into() }], (0, 0));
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
        Effect::Scale { w: 50.0, h: 50.0 },
        Effect::Offset { x: 10.0, y: 0.0 },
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
fn keyed_crop_geometry_is_only_its_static_base() {
    // `Effect::geometry` models the static chain; `Effect::chain` itself
    // does not refuse keys (the exporter's `effect_chain` does). Pin that
    // so a caller cannot mistake the static base for the keyed window.
    let effects = vec![Effect::Crop {
        x: 10.0,
        y: 10.0,
        w: 80.0,
        h: 80.0,
        keys: vec![CropKey {
            at: Seconds::from_integer(0),
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
            ease: Ease::Linear,
        }],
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
        vec![Effect::Scale { w: 100.0, h: 100.0 }],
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
    let zoom = Effect::geometry(&[Effect::Scale { w: 200.0, h: 200.0 }], canvas);
    assert_eq!(zoom.visible(), (0, 0, 1920, 1080));
    assert!(zoom.changes_picture());
    assert_eq!(
        zoom.project(0.0, 0.0, 1.0, 1.0),
        (-960.0, -540.0, 3840.0, 2160.0)
    );

    let off = Effect::geometry(&[Effect::Offset { x: 100.0, y: 0.0 }], canvas);
    assert!(off.is_empty());
    assert!(off.changes_picture());
}
