use super::*;

/// Every variant must be reachable from the `:cmd` grammar *and*
/// from the CLI — the parity tests prove it mechanically with
/// `Action::slot`.
#[test]
fn every_action_has_a_colon_spelling() {
    const SPECS: &[&str] = &[
        "trim-in",
        "trim-out",
        "split",
        "gap",
        "delete",
        "yank",
        "paste",
        "speed 200 --clip 1",
        "extend --clip 1 --edge in --to 2",
        "purge",
        "track add video",
        "track mute",
        "track rm 1",
        "media rm 1",
        "undo",
        "redo",
        "transition --at 3",
        "effect crop --clip 1 --x 10 --w 90",
        "effect rm --clip 1 --index 0",
        "effect clear --clip 1",
        "delete --from-seg 1 --to-seg 2",
        "yank --from-seg 1 --to-seg 2",
        "paste --range --at 3",
        "annotation add hi --asset 1 --time 0",
        "annotation add hi --timeline --at 1",
        "annotation rm 1",
        "annotation resolve 1",
        "annotation retitle 1 hello",
        "effect crop --clip 1 --at 1 --x 10 --w 90",
        "annotation add --marker Intro --timeline --at 2",
    ];
    let mut seen = vec![false; SLOTS];
    for spec in SPECS {
        let a = parse(spec, &defaults()).unwrap_or_else(|e| panic!("{spec:?}: {e}"));
        let s = a.slot();
        assert!(!seen[s], "{spec:?} duplicates slot {s}");
        seen[s] = true;
    }
    assert!(seen.iter().all(|&s| s), "uncovered slots: {seen:?}");
}

#[test]
fn trim_targets_are_stable_and_exclusive() {
    // `--at` names the new edge; `--clip`/`--seg` name the segment that must
    // contain it. Omitting both keeps the positional rule.
    assert_eq!(
        parse("trim-in --at 2 --clip 3", &defaults()),
        Ok(Action::TrimIn {
            track: 5,
            at: 2.0,
            ripple: false,
            target: Some(TrimTarget::Clip(3)),
        })
    );
    assert_eq!(
        parse("trim-out --at 1 --seg 0 --ripple", &defaults()),
        Ok(Action::TrimOut {
            track: 5,
            at: 1.0,
            ripple: true,
            target: Some(TrimTarget::Segment(0)),
        })
    );
    assert_eq!(
        parse("trim-out --at 1", &defaults()),
        Ok(Action::TrimOut {
            track: 5,
            at: 1.0,
            ripple: false,
            target: None,
        })
    );
    assert!(parse("trim-in --at 2 --clip 3 --seg 1", &defaults()).is_err());
    // `--at` is still required even with a stable target.
    assert!(
        parse(
            "trim-in --clip 3",
            &ParseDefaults {
                at: None,
                ..defaults()
            }
        )
        .is_err()
    );
}

#[test]
fn range_flags_are_paired_and_exclusive() {
    assert!(parse("delete --from-seg 1", &defaults()).is_err());
    assert!(parse("delete --to-seg 2", &defaults()).is_err());
    assert!(parse("delete --from-seg 2 --to-seg 1", &defaults()).is_err());
    assert!(parse("delete --from-seg 1 --to-seg 2 --at 3", &defaults()).is_err());
    assert!(parse("yank --from-seg 1 --to-seg 2 --clip 3", &defaults()).is_err());
    assert!(parse("paste --range --ripple", &defaults()).is_err());
}

#[test]
fn transition_defaults_to_twelve_frames() {
    assert_eq!(
        parse("transition --at 3", &defaults()),
        Ok(Action::Transition {
            track: 5,
            at: 3.0,
            kind: TransitionKind::Dissolve,
            len: TransitionLen::Frames(DEFAULT_TRANSITION_FRAMES),
        })
    );
}

#[test]
fn a_transition_needs_a_positive_length() {
    for spec in [
        "transition --at 2 --frames 0",
        "transition --at 2 --dur 0",
        "transition --at 2 --dur -1",
    ] {
        match parse(spec, &defaults()) {
            Err(ParseError::Invalid(message)) => {
                assert!(message.contains("must be positive"), "{spec}: {message}");
            }
            other => panic!("{spec} should need a positive length, got {other:?}"),
        }
    }
}

#[test]
fn the_colon_grammar_mirrors_the_cli_flags() {
    assert_eq!(
        parse("delete --at 3 --ripple --track 2", &defaults()),
        Ok(Action::Delete {
            track: 1,
            target: Target::At(3.0),
            ripple: true,
        })
    );
    assert_eq!(
        parse("yank --clip 9", &defaults()),
        Ok(Action::Yank {
            track: 5,
            target: Target::Clip(9),
        })
    );
    assert_eq!(
        parse("extend --seg 2 --edge out --to -1.5 --ripple", &defaults()),
        Ok(Action::Extend {
            track: 5,
            target: Target::Segment(2),
            edge: Edge::Out,
            to: -1.5,
            ripple: true,
        })
    );
}

#[test]
fn effect_removal_parses() {
    assert_eq!(
        parse("effect rm --clip 4 --index 1 --track 1", &defaults()),
        Ok(Action::RemoveEffect {
            track: 0,
            clip: 4,
            index: Some(1),
        })
    );
    // Without `--index` the last effect is the one dropped.
    assert_eq!(
        parse("effect rm --clip 4", &defaults()),
        Ok(Action::RemoveEffect {
            track: 5,
            clip: 4,
            index: None,
        })
    );
    assert_eq!(
        parse("effect clear --clip 4", &defaults()),
        Ok(Action::ClearEffects { track: 5, clip: 4 })
    );
}

#[test]
fn effect_eq_defaults_to_a_neutral_filter() {
    // ffmpeg's `eq` is neutral at contrast 1 / saturation 1. Defaulting
    // them to 0 flattened and desaturated the clip even when only
    // `--brightness` was asked for.
    let Action::AddEffect { effect, .. } =
        parse("effect --clip 1 eq --brightness -0.2", &defaults()).unwrap()
    else {
        panic!("expected an effect")
    };
    assert_eq!(
        effect,
        Effect::Eq {
            brightness: -0.2,
            contrast: 1.0,
            saturation: 1.0
        }
    );
    assert_eq!(
        Effect::chain(std::slice::from_ref(&effect), (0, 0)),
        "eq=brightness=-0.2:contrast=1:saturation=1",
        "the neutral values reach the graph"
    );
}

// `--index` on an add is a replace, not an append (the CLI and `:cmd`
// share this grammar).
#[test]
fn effect_index_replaces_a_row() {
    let Action::AddEffect { effect, index, .. } =
        parse("effect eq --clip 1 --index 0", &defaults()).unwrap()
    else {
        panic!("expected an effect")
    };
    assert_eq!(index, Some(0));
    assert_eq!(
        effect,
        Effect::Eq {
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0
        }
    );
}

// Crop edges are percentages toward the opposite side: 0 = the frame
// edge, 100 = the other edge. 25 off each side of 1920×1080 masks the
// outer quarter but keeps the middle half in place.
#[test]
fn crop_is_a_percentage_window() {
    let Action::AddEffect { effect, .. } = parse(
        "effect crop --clip 1 --x 25 --y 25 --w 50 --h 50",
        &defaults(),
    )
    .unwrap() else {
        panic!("expected an effect")
    };
    assert_eq!(
        effect,
        Effect::Crop {
            x: 25.0,
            y: 25.0,
            w: 100.0 - 25.0 - 25.0,
            h: 100.0 - 25.0 - 25.0,
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        }
    );
    assert_eq!(
        Effect::chain(std::slice::from_ref(&effect), (1920, 1080)),
        "format=yuva420p,crop=960:540:480:270,\
         pad=1920:1080:480:270:color=black@0"
    );
    assert_eq!(effect.details(), "50×50 @ 25,25");

    // Omitting the window leaves the frame unchanged (full size) and
    // renders no filter at all.
    let Action::AddEffect { effect, .. } = parse("effect crop --clip 1", &defaults()).unwrap()
    else {
        panic!("expected an effect")
    };
    assert_eq!(Effect::chain(&[effect], (1920, 1080)), "");

    // An asymmetric window: x 10% of 1920 = 192; y 25% of 1080 = 270.
    let Action::AddEffect { effect, .. } = parse(
        "effect crop --clip 1 --x 10 --y 25 --w 90 --h 75",
        &defaults(),
    )
    .unwrap() else {
        panic!("expected an effect")
    };
    assert_eq!(
        Effect::chain(std::slice::from_ref(&effect), (1920, 1080)),
        "format=yuva420p,crop=1728:810:192:270,\
         pad=1920:1080:192:270:color=black@0"
    );
}

// Scale is a percentage of the picture at that point; 100 (the default) is
// a no-op, and below 100 pads transparently so a lower track shows through.
#[test]
fn scale_is_percentages_with_a_100_default() {
    let Action::AddEffect { effect, .. } = parse("effect scale --clip 1", &defaults()).unwrap()
    else {
        panic!("expected an effect")
    };
    assert_eq!(effect, Effect::Scale { w: 100.0, h: 100.0 });
    assert_eq!(
        Effect::chain(&[effect], (1920, 1080)),
        "",
        "100% renders nothing (the caller drops empty filters)"
    );

    let Action::AddEffect { effect, .. } =
        parse("effect scale --clip 1 --w 50 --h 200", &defaults()).unwrap()
    else {
        panic!("expected an effect")
    };
    // 50%×200% of 1920×1080: a 960×2160 picture clipped to the centre
    // 1080 rows, then padded left/right to the canvas.
    assert_eq!(
        Effect::chain(std::slice::from_ref(&effect), (1920, 1080)),
        "format=yuva420p,scale=960:2160,crop=960:1080:0:540,\
         pad=1920:1080:480:0:color=black@0"
    );
    assert_eq!(effect.details(), "50% × 200%");

    let Action::AddEffect { effect, .. } =
        parse("effect scale --clip 1 --w 50 --h 50", &defaults()).unwrap()
    else {
        panic!("expected an effect")
    };
    assert_eq!(
        Effect::chain(std::slice::from_ref(&effect), (1920, 1080)),
        "format=yuva420p,scale=960:540,pad=1920:1080:480:270:color=black@0"
    );
}

// Crop after scale resolves against the *scaled picture*, not the canvas:
// "scale 50, crop x 30%" removes the left 30% of the small picture.
#[test]
fn crop_after_scale_resolves_against_the_scaled_picture() {
    let effects = vec![
        Effect::Scale { w: 50.0, h: 50.0 },
        Effect::Crop {
            x: 30.0,
            y: 0.0,
            w: 100.0 - 30.0 - 0.0,
            h: 100.0 - 0.0 - 0.0,
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        },
    ];
    // 320×240 → a 160×120 picture at (80,60); 30% of 160 = 48 px.
    assert_eq!(
        Effect::chain(&effects, (320, 240)),
        "format=yuva420p,scale=160:120,pad=320:240:80:60:color=black@0,\
         format=yuva420p,crop=112:120:128:60,pad=320:240:128:60:color=black@0"
    );
    assert!(Effect::masks(&effects, (320, 240)));
}

// Offset moves the picture by a percentage of the canvas; the vacated
// area is transparent and the overflow is clipped.
#[test]
fn offset_moves_the_picture_on_the_canvas() {
    let Action::AddEffect { effect, .. } =
        parse("effect offset --clip 1 --x 10 --y -5", &defaults()).unwrap()
    else {
        panic!("expected an effect")
    };
    assert_eq!(effect, Effect::Offset { x: 10.0, y: -5.0 });
    assert_eq!(effect.details(), "x 10% · y -5%");
    // +10% of 640 = 64 px right: the left 64 px is vacated, the right
    // 64 px of the picture is clipped.
    let right = Effect::Offset { x: 10.0, y: 0.0 };
    assert_eq!(
        Effect::chain(std::slice::from_ref(&right), (640, 360)),
        "format=yuva420p,crop=576:360:0:0,pad=640:360:64:0:color=black@0"
    );
    // -5% of 360 = 18 px up.
    let up = Effect::Offset { x: 0.0, y: -5.0 };
    assert_eq!(
        Effect::chain(std::slice::from_ref(&up), (640, 360)),
        "format=yuva420p,crop=640:342:0:18,pad=640:360:0:0:color=black@0"
    );
    assert!(Effect::masks(&[effect], (640, 360)));

    // ±100% of the canvas is fully off screen: a transparent layer, not
    // a 2 px sliver at the edge.
    let off = "format=yuva420p,colorchannelmixer=rr=0:gg=0:bb=0:aa=0";
    for x in [100.0, -100.0] {
        let shifted = Effect::Offset { x, y: 0.0 };
        assert_eq!(
            Effect::chain(std::slice::from_ref(&shifted), (640, 360)),
            off,
            "offset x={x}%"
        );
        assert!(Effect::masks(&[shifted], (640, 360)));
    }
    for y in [100.0, -100.0] {
        let shifted = Effect::Offset { x: 0.0, y };
        assert_eq!(
            Effect::chain(std::slice::from_ref(&shifted), (640, 360)),
            off,
            "offset y={y}%"
        );
    }

    // 0/0 is a no-op.
    assert_eq!(
        Effect::chain(&[Effect::Offset { x: 0.0, y: 0.0 }], (640, 360)),
        ""
    );
}

// On a picture that scale/crop already moved right, 80% is 80% of the
// remaining distance to the edge, so part of it is still visible.
#[test]
fn offset_counts_the_distance_to_the_edge() {
    let effects = vec![
        Effect::Scale { w: 50.0, h: 50.0 },
        Effect::Crop {
            x: 30.0,
            y: 0.0,
            w: 100.0 - 30.0 - 0.0,
            h: 100.0 - 0.0 - 0.0,
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        },
        Effect::Offset { x: 80.0, y: 0.0 },
    ];
    // The 160×120 scale is cropped to 112×120 at (128,60); 80% of the
    // 192 px to the right edge is 154 px, leaving a 38 px strip.
    let chain = Effect::chain(&effects, (320, 240));
    assert!(
        chain.ends_with("crop=38:120:0:0,pad=320:240:282:60:color=black@0"),
        "{chain}"
    );

    // 100% covers the whole distance: fully off-screen.
    let off = vec![
        Effect::Scale { w: 50.0, h: 50.0 },
        Effect::Crop {
            x: 30.0,
            y: 0.0,
            w: 100.0 - 30.0 - 0.0,
            h: 100.0 - 0.0 - 0.0,
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        },
        Effect::Offset { x: 100.0, y: 0.0 },
    ];
    assert!(
        Effect::chain(&off, (320, 240)).ends_with("colorchannelmixer=rr=0:gg=0:bb=0:aa=0"),
        "{chain}"
    );
}

#[test]
fn bad_effect_percentages_are_refused() {
    let d = ParseDefaults::default();
    for spec in [
        "effect crop --clip 1 --x 101",
        "effect crop --clip 1 --x 100",
        "effect crop --clip 1 --x 99.5",
        "effect crop --clip 1 --y 100",
        "effect crop --clip 1 --x 60 --w 50",
        "effect crop --clip 1 --y 60 --h 50",
        "effect scale --clip 1 --w 0",
        "effect scale --clip 1 --h 1001",
        "effect offset --clip 1 --x 101",
        "effect offset --clip 1 --y -101",
        // Percentages are plain numbers: a timecode/rational is not a width
        // (this used to parse in `:cmd` but not the CLI).
        "effect crop --clip 1 --w 0:00:50",
        "effect scale --clip 1 --h 3/2",
    ] {
        assert!(
            matches!(parse(spec, &d), Err(ParseError::Invalid(_))),
            "{spec:?} was accepted"
        );
    }
    for (spec, word) in [
        ("effect crop --clip 1 --x 100", "crop x leaves"),
        ("effect crop --clip 1 --x 99.5", "crop x leaves"),
        ("effect crop --clip 1 --y 100", "crop y leaves"),
    ] {
        let err = parse(spec, &d).unwrap_err().to_string();
        assert!(err.contains(word), "{spec:?}: {err}");
    }
}

#[test]
fn defaults_fill_in_the_playhead_track_and_clip() {
    assert_eq!(
        parse("split", &defaults()),
        Ok(Action::Split { track: 5, at: 7.5 })
    );
    assert_eq!(
        parse("speed 50", &defaults()),
        Ok(Action::SetSpeed {
            track: 5,
            clip: 42,
            rate: Seconds::new(1, 2),
        })
    );
    // `:effect` falls back to the clip under the playhead too (it used to
    // demand an explicit `--clip`, unlike every other clip-addressed verb).
    match parse("effect eq", &defaults()) {
        Ok(Action::AddEffect { track, clip, .. }) => {
            assert_eq!((track, clip), (5, 42), "the playhead's clip fills in")
        }
        other => panic!("expected an effect action, got {other:?}"),
    }
    // No playhead to fall back to (the CLI case): refuse instead of
    // guessing a position.
    let bare = ParseDefaults::default();
    assert!(matches!(parse("split", &bare), Err(ParseError::Invalid(_)),));
}

#[test]
fn a_gap_needs_a_positive_length() {
    let d = ParseDefaults::default();
    assert!(matches!(
        parse("gap --at 1 --frames 0", &d),
        Err(ParseError::Invalid(msg)) if msg.contains("at least one frame")
    ));
    assert!(matches!(
        parse("gap --at 1 --dur -2", &d),
        Err(ParseError::Invalid(msg)) if msg.contains("positive length")
    ));
    assert!(parse("gap --at 1 --frames 3", &d).is_ok());
}

/// An explicit `--at` works with no playhead default (the parser used
/// to evaluate its fallback eagerly, so `--at 1` reported "no position
/// given" whenever the front-end had no default position).
#[test]
fn explicit_flags_work_without_defaults() {
    let bare = ParseDefaults::default();
    assert_eq!(
        parse("split --at 1.5", &bare),
        Ok(Action::Split { track: 0, at: 1.5 })
    );
    assert_eq!(
        parse("delete --clip 3 --ripple", &bare),
        Ok(Action::Delete {
            track: 0,
            target: Target::Clip(3),
            ripple: true,
        })
    );
}

#[test]
fn track_mute_names_a_bad_position() {
    // A non-number used to be swallowed by `unwrap_or(0)` and reported as
    // "1-based, got 0", which points at the wrong problem.
    assert_eq!(
        parse("track mute 2", &defaults()),
        Ok(Action::TrackMute { track: 1 })
    );
    assert!(matches!(
        parse("track mute abc", &defaults()),
        Err(ParseError::Invalid(msg)) if msg.contains("expects a number")
    ));
    assert!(matches!(
        parse("track mute 0", &defaults()),
        Err(ParseError::Invalid(msg)) if msg.contains("1-based")
    ));
}

#[test]
fn unknown_verbs_and_bad_flags_stay_apart() {
    // Unknown verbs may be another front-end's command; bad flags on a
    // known verb are always an error.
    assert_eq!(
        parse("export -o out.mp4", &defaults()),
        Err(ParseError::Unknown("export".to_string()))
    );
    assert!(matches!(
        parse("split --bogus 1", &defaults()),
        Err(ParseError::Invalid(_))
    ));
    assert!(matches!(
        parse("delete --at 1 --clip 2", &defaults()),
        Err(ParseError::Invalid(_))
    ));
    // The CLI's short flag works in the shared tokenizer too.
    let (verb, mut f) = split_args("export -o out.mp4").unwrap();
    assert_eq!(verb, "export");
    assert_eq!(f.take("out").as_deref(), Some("out.mp4"));
    assert!(f.positional().is_none(), "no stray positionals");
}

#[test]
fn an_optional_boolean_flag_distinguishes_bare_true_from_false() {
    let (_, mut f) = split_args("sequence audio --normalize --fade-in 0.5").unwrap();
    assert_eq!(f.take_opt("normalize"), Some(None), "bare means true");
    assert_eq!(f.take("fade-in").as_deref(), Some("0.5"));

    let (_, mut f) = split_args("sequence audio --normalize false").unwrap();
    assert_eq!(f.take_opt("normalize"), Some(Some("false".into())));
    assert_eq!(f.positional().as_deref(), Some("audio"));
    assert!(f.positional().is_none(), "the value was consumed");

    let (_, mut f) = split_args("sequence audio --normalize=false").unwrap();
    assert_eq!(f.take_opt("normalize"), Some(Some("false".into())));

    let (_, mut f) = split_args("sequence audio --fade-in 1").unwrap();
    assert_eq!(f.take_opt("normalize"), None, "absent is not a false");
}

#[test]
fn bool_flags_refuse_inline_values() {
    // clap takes a strict bool as bare (`--range`), so `:cmd` must too.
    // Silently dropping the `=false` turned a refusal into a paste.
    for (spec, flag) in [
        ("paste --at 3 --range=false", "range"),
        ("delete --at 3 --ripple=false", "ripple"),
        ("annotation add hi --timeline=false --at 1", "timeline"),
        (
            "annotation add --expect absent --timeline --at 1 --black=false",
            "black",
        ),
        (
            "annotation add --expect crop-stable --timeline --at 1 --no-hold-size=false",
            "no-hold-size",
        ),
    ] {
        match parse(spec, &defaults()) {
            Err(ParseError::Invalid(msg)) => assert!(
                msg.contains(&format!("--{flag} takes no value")),
                "{spec:?}: {msg}"
            ),
            other => panic!("{spec:?} parsed as {other:?}"),
        }
    }
    // The bare spelling still means true.
    assert_eq!(
        parse("paste --range --at 3", &defaults()),
        Ok(Action::PasteRange { track: 5, at: 3.0 })
    );
}

/// The TUI's process commands (`:cache`, `:detect`, `:edl-import`,
/// `:otio-import`) share [`split_args`] with the edits but parse their flags
/// in `nle-cli`, never through `action::parse`. A strict clap bool missing
/// from [`BOOL_FLAGS`] therefore split into a value: `--dry-run=false`
/// reached `take_bool` as an option with `Some("false")`, which `take_bool`
/// reads as *present*, so the flag silently meant `true`.
#[test]
fn process_bool_flags_are_strict_like_clap() {
    let (verb, mut f) = split_args("cache prune --dry-run").unwrap();
    assert_eq!(verb, "cache");
    assert_eq!(f.positional().as_deref(), Some("prune"));
    assert!(f.take_bool("dry-run"), "bare --dry-run is true");
    assert!(f.finish(":cache prune").is_ok(), "the flag was consumed");

    for (spec, flag) in [
        ("cache prune --dry-run=false", "dry-run"),
        ("detect --append=false", "append"),
        ("detect --no-gaps=false", "no-gaps"),
        ("detect --video-only=false", "video-only"),
        ("detect --list=false", "list"),
        ("edl-import --force=false", "force"),
        ("otio-import --force=false", "force"),
    ] {
        match split_args(spec) {
            Err(ParseError::Invalid(msg)) => assert!(
                msg.contains(&format!("--{flag} takes no value")),
                "{spec:?}: {msg}"
            ),
            _ => panic!("{spec:?} was accepted"),
        }
    }
}

// Tab-completed paths come back quoted; the shared tokenizer must hand them
// to `:add`/`:import` as one argument (the shell would do this for the CLI).
#[test]
fn a_quoted_path_is_one_argument() {
    let (verb, mut f) = split_args("add \"/m/my clip.mp4\" --at 2").unwrap();
    assert_eq!(verb, "add");
    assert_eq!(f.positional().as_deref(), Some("/m/my clip.mp4"));
    assert_eq!(f.take("at").as_deref(), Some("2"));
    assert!(f.positional().is_none());

    let (_, mut f) = split_args("add /m/my\\ clip.mp4").unwrap();
    assert_eq!(f.positional().as_deref(), Some("/m/my clip.mp4"));

    assert!(matches!(
        split_args("add \"unterminated"),
        Err(ParseError::Invalid(_))
    ));
}

// ------------------------------------------------------------ annotation markers

/// `--marker [TEXT]` is the chapter form: a timeline point or range, with an
/// optional title, and no note/check flags.
#[test]
fn annotation_markers_take_a_title_range_and_nothing_else() {
    let marker = |spec: &str| match parse(spec, &defaults()) {
        Ok(Action::AnnotationAddSequence {
            kind: AnnotationKind::Marker { text },
            ..
        })
        | Ok(Action::AnnotationAddAt {
            kind: AnnotationKind::Marker { text },
            ..
        }) => text,
        other => panic!("{spec:?} parsed as {other:?}"),
    };
    assert_eq!(
        parse(
            "annotation add --marker --timeline --at 2 --track 1",
            &defaults()
        ),
        Ok(Action::AnnotationAddSequence {
            at: 2.0,
            kind: AnnotationKind::Marker { text: None },
        })
    );
    assert_eq!(
        marker("annotation add --marker Intro --timeline --at 2"),
        Some("Intro".to_string())
    );
    assert_eq!(
        parse(
            "annotation add --marker \"cold open\" --timeline --at 1 --to 2",
            &defaults()
        ),
        Ok(Action::AnnotationAddAt {
            track: 5,
            at: 1.0,
            to: Some(2.0),
            kind: AnnotationKind::Marker {
                text: Some("cold open".to_string()),
            },
        })
    );
    // A blank title is a bare marker, not an invalid annotation.
    assert_eq!(marker("annotation add --marker= --timeline --at 2"), None);
    // The catalog form has no reserved verbs: a chapter titled "next" is
    // fine through `:annotation add --marker`, only bare `:marker` reserves
    // the word. Every offending source flag is consumed so the error names
    // the rule, not "unknown option {second}".
    assert_eq!(
        marker("annotation add --marker next --timeline --at 1"),
        Some("next".to_string())
    );
    let err = parse(
        "annotation add --marker T --timeline --at 1 --asset 1 --group 2",
        &defaults(),
    )
    .unwrap_err();
    assert!(format!("{err}").contains("--asset/--group/--time"), "{err}");
    // Marker, note text and a check are alternatives; a source anchor is not
    // a chapter.
    assert!(
        parse(
            "annotation add note --marker --timeline --at 1",
            &defaults()
        )
        .is_err()
    );
    assert!(
        parse(
            "annotation add --marker --expect cam --timeline --at 1 --asset 1",
            &defaults()
        )
        .is_err()
    );
    assert!(parse("annotation add --marker --at 1", &defaults()).is_err());
    assert!(
        parse(
            "annotation add --marker --timeline --at 1 --asset 1",
            &defaults()
        )
        .is_err()
    );
}

/// A combined invalid input still reports the conflict the old parser named
/// first: the shared decision moved extraction around, and these are the
/// messages a user actually sees.
#[test]
fn annotation_add_keeps_the_original_conflict_order() {
    let message = |spec: &str| match parse(spec, &defaults()) {
        Err(e) => e.to_string(),
        Ok(action) => panic!("{spec:?} parsed as {action:?}"),
    };
    assert!(
        message("annotation add note --marker --at 1").contains("do not also pass TEXT"),
        "marker + text is named before the missing --timeline"
    );
    assert!(
        message("annotation add note --expect cam --timeline --at 1").contains("not both"),
        "text + --expect is named before the check payload is parsed"
    );
    assert!(
        message("annotation add TEXT --time bad").contains("exactly one of --asset"),
        "a source note names its missing subject before parsing --time"
    );
    assert!(
        message("annotation add note --timeline --at bad --asset 1")
            .contains("cannot carry --asset"),
        "a timeline note names the source-flag misuse before parsing --at"
    );
    assert!(
        message("annotation add --marker T --timeline --at 1 --time bad")
            .contains("drop --asset/--group/--time"),
        "a marker names the source-flag misuse before parsing --time"
    );
}

// ------------------------------------------------------------ annotation expectations

/// The `:annotation add --expect` grammar is the CLI's: every check, the
/// same core defaults, and the same "this flag is not yours" refusal.
#[test]
fn annotation_expectations_mirror_the_cli_flags() {
    use crate::expect::Expectation;

    let expect = |spec: &str| match parse(spec, &defaults()) {
        Ok(Action::AnnotationAddAt {
            kind: AnnotationKind::Expectation { expect },
            ..
        }) => expect,
        other => panic!("{spec:?} parsed as {other:?}"),
    };

    assert_eq!(
        expect("annotation add --expect cam --timeline --at 1 --asset 2"),
        Expectation::Cam {
            asset: Some(2),
            group: None,
            tolerance_frames: 0,
        }
    );
    assert_eq!(
        expect("annotation add --expect cam --timeline --at 1 --group 3 --tolerance-frames 4"),
        Expectation::Cam {
            asset: None,
            group: Some(3),
            tolerance_frames: 4,
        }
    );
    assert_eq!(
        expect("annotation add --expect crop-stable --timeline --at 1"),
        Expectation::CropStable {
            max_move_pct_per_sec: 25.0,
            hold_size: true,
        }
    );
    assert_eq!(
        expect(
            "annotation add --expect crop-stable --timeline --at 1 --max-move 10 --no-hold-size"
        ),
        Expectation::CropStable {
            max_move_pct_per_sec: 10.0,
            hold_size: false,
        }
    );
    assert_eq!(
        expect("annotation add --expect work-in-frame --timeline --at 1"),
        Expectation::WorkInFrame { margin_pct: 5.0 }
    );
    assert_eq!(
        expect(
            "annotation add --expect subject-in-frame --timeline --at 1 --asset 1 \
             --product a1-0000000000000000 --label face --subject-id spk-2 \
             --margin 7 --min-confidence 0.5 --tolerance-frames 2"
        ),
        Expectation::SubjectInFrame {
            product: "a1-0000000000000000".into(),
            asset: 1,
            label: "face".into(),
            subject_id: Some("spk-2".into()),
            margin_pct: 7.0,
            min_confidence: 0.5,
            tolerance_frames: 2,
        }
    );
    assert_eq!(
        expect(
            "annotation add --expect subject-in-frame --timeline --at 1 --asset 1 \
             --product a1-0000000000000000 --label face"
        ),
        Expectation::SubjectInFrame {
            product: "a1-0000000000000000".into(),
            asset: 1,
            label: "face".into(),
            subject_id: None,
            margin_pct: 5.0,
            min_confidence: 0.0,
            tolerance_frames: 0,
        }
    );
    assert_eq!(
        expect(
            "annotation add --expect words-complete --timeline --at 1 --min-coverage 0.5 --transcript t1-0000000000000000"
        ),
        Expectation::WordsComplete {
            min_coverage: 0.5,
            transcript: Some("t1-0000000000000000".into()),
        }
    );
    assert_eq!(
        expect("annotation add --expect absent --timeline --at 1 --black"),
        Expectation::Absent {
            asset: None,
            group: None,
            black: true,
            tolerance_frames: 0,
        }
    );
    assert_eq!(
        expect("annotation add --expect no-sliver --timeline --at 1 --asset 1"),
        Expectation::NoSliver {
            min_frames: 2,
            asset: Some(1),
        }
    );
    // A check flag with no value is a parse error, not a silent `true`.
    assert!(
        parse(
            "annotation add --expect cam --timeline --at 1 --asset 1 --black",
            &defaults()
        )
        .is_err()
    );
}

/// A check owns its flags; the same rule guards the `:cmd` line, and an
/// expectation without a render span is refused.
#[test]
fn annotation_expectations_reject_stray_flags() {
    let invalid = |spec: &str| match parse(spec, &defaults()) {
        Err(ParseError::Invalid(msg)) => msg,
        other => panic!("{spec:?} parsed as {other:?}"),
    };
    // `--black` is an absent flag.
    let msg = invalid("annotation add --expect cam --timeline --at 1 --asset 1 --black");
    assert!(
        msg.contains("--black does not apply to the cam check"),
        "{msg}"
    );
    // A group is not a no_sliver selector.
    let msg = invalid("annotation add --expect no-sliver --timeline --at 1 --group 1");
    assert!(msg.contains("--group does not apply"), "{msg}");
    // A subject check names an asset, a product and a label.
    let msg = invalid(
        "annotation add --expect subject-in-frame --timeline --at 1 --asset 1 \
         --label face",
    );
    assert!(msg.contains("--product"), "{msg}");
    let msg = invalid(
        "annotation add --expect subject-in-frame --timeline --at 1 \
         --product a1-0000000000000000 --label face",
    );
    assert!(msg.contains("--asset"), "{msg}");
    let msg =
        invalid("annotation add --expect cam --timeline --at 1 --asset 1 --min-confidence 0.5");
    assert!(msg.contains("--min-confidence does not apply"), "{msg}");
    // No check at all: `--expect` is what makes it a check.
    let msg = invalid("annotation add note --timeline --at 1 --asset 1");
    assert!(msg.contains("cannot carry --asset"), "{msg}");
    // A note and a check are alternatives.
    let msg = invalid("annotation add note --expect cam --timeline --at 1 --asset 1");
    assert!(msg.contains("not both"), "{msg}");
    // An expectation needs a timeline range: a source anchor has no render.
    assert!(parse("annotation add --expect cam --at 1 --asset 1", &defaults()).is_err());
    let msg = invalid("annotation add --expect nope --timeline --at 1");
    assert!(msg.contains("unknown expect check"), "{msg}");
    // A check flag on a plain note is an unknown option (it never vanishes).
    assert!(
        parse(
            "annotation add note --asset 1 --time 0 --black",
            &defaults()
        )
        .is_err()
    );
}

// ------------------------------------------------------------ run
