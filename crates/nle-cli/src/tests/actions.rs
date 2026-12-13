use super::*;

/// Every catalog action is reachable from the CLI — through the same
/// [`to_action`] mapping `main` dispatches with. A new `Action`
/// variant without a CLI spelling fails this.
#[test]
fn every_action_is_reachable_from_the_cli() {
    let cmds = [
        Cmd::TrimIn {
            at: "1".into(),
            track: 1,
            ripple: false,
            clip: None,
            seg: None,
        },
        Cmd::TrimOut {
            at: "1".into(),
            track: 1,
            ripple: false,
            clip: None,
            seg: None,
        },
        Cmd::Split {
            at: "1".into(),
            track: 1,
        },
        Cmd::Gap {
            at: "1".into(),
            frames: Some(3),
            dur: None,
            track: 1,
        },
        Cmd::Delete {
            at: Some("1".into()),
            clip: None,
            seg: None,
            from_seg: None,
            to_seg: None,
            track: 1,
            ripple: false,
        },
        Cmd::Delete {
            at: None,
            clip: None,
            seg: None,
            from_seg: Some(1),
            to_seg: Some(2),
            track: 1,
            ripple: false,
        },
        Cmd::Yank {
            at: Some("1".into()),
            clip: None,
            seg: None,
            from_seg: None,
            to_seg: None,
            track: 1,
        },
        Cmd::Yank {
            at: None,
            clip: None,
            seg: None,
            from_seg: Some(1),
            to_seg: Some(2),
            track: 1,
        },
        Cmd::Paste {
            at: "1".into(),
            track: 1,
            ripple: false,
            range: false,
        },
        Cmd::Paste {
            at: "1".into(),
            track: 1,
            ripple: false,
            range: true,
        },
        Cmd::Speed {
            id: 1,
            rate: "2".into(),
            track: 1,
        },
        Cmd::Extend {
            clip: Some(1),
            seg: None,
            at: None,
            edge: "in".into(),
            to: "2".into(),
            track: 1,
            ripple: false,
        },
        Cmd::PurgeStumps { track: None },
        Cmd::Track {
            action: TrackCmd::Add {
                kind: TrackKindArg::Video,
            },
        },
        Cmd::Track {
            action: TrackCmd::Mute { index: None },
        },
        Cmd::Track {
            action: TrackCmd::Rm { index: 1 },
        },
        Cmd::Media {
            action: MediaCmd::Rm { id: 1 },
        },
        Cmd::Undo {},
        Cmd::Redo {},
        Cmd::Transition {
            kind: None,
            at: "1".into(),
            frames: Some(3),
            dur: None,
            percent: None,
            track: 1,
        },
        Cmd::Effect {
            kind: "crop".into(),
            clip: 1,
            track: 1,
            index: None,
            w: None,
            h: None,
            x: None,
            y: None,
            brightness: None,
            contrast: None,
            saturation: None,
            at: None,
            ease: None,
            path: None,
        },
        Cmd::Effect {
            kind: "crop".into(),
            clip: 1,
            track: 1,
            index: None,
            w: Some(90.0),
            h: None,
            x: Some(10.0),
            y: None,
            brightness: None,
            contrast: None,
            saturation: None,
            at: Some("1".into()),
            ease: None,
            path: None,
        },
        Cmd::Effect {
            kind: "rm".into(),
            clip: 1,
            track: 1,
            index: Some(0),
            w: None,
            h: None,
            x: None,
            y: None,
            brightness: None,
            contrast: None,
            saturation: None,
            at: None,
            ease: None,
            path: None,
        },
        Cmd::Effect {
            kind: "clear".into(),
            clip: 1,
            track: 1,
            index: None,
            w: None,
            h: None,
            x: None,
            y: None,
            brightness: None,
            contrast: None,
            saturation: None,
            at: None,
            ease: None,
            path: None,
        },
        Cmd::Annotation {
            action: AnnotationCmd::Add {
                text: Some("hi".into()),
                asset: Some(1),
                group: None,
                time: Some("0".into()),
                timeline: false,
                at: None,
                to: None,
                track: 1,
                marker: None,
                expect: None,
                tolerance_frames: None,
                max_move: None,
                no_hold_size: false,
                margin: None,
                min_coverage: None,
                transcript: None,
                product: None,
                label: None,
                subject_id: None,
                min_confidence: None,
                black: false,
                min_frames: None,
            },
        },
        Cmd::Annotation {
            action: AnnotationCmd::Add {
                text: Some("pin".into()),
                asset: None,
                group: None,
                time: None,
                timeline: true,
                at: Some("1".into()),
                to: None,
                track: 1,
                marker: None,
                expect: None,
                tolerance_frames: None,
                max_move: None,
                no_hold_size: false,
                margin: None,
                min_coverage: None,
                transcript: None,
                product: None,
                label: None,
                subject_id: None,
                min_confidence: None,
                black: false,
                min_frames: None,
            },
        },
        Cmd::Annotation {
            action: AnnotationCmd::Add {
                text: None,
                asset: None,
                group: None,
                time: None,
                timeline: true,
                at: Some("1".into()),
                to: None,
                track: 1,
                marker: Some("Intro".into()),
                expect: None,
                tolerance_frames: None,
                max_move: None,
                no_hold_size: false,
                margin: None,
                min_coverage: None,
                transcript: None,
                product: None,
                label: None,
                subject_id: None,
                min_confidence: None,
                black: false,
                min_frames: None,
            },
        },
        Cmd::Annotation {
            action: AnnotationCmd::Retitle {
                id: 1,
                text: "Intro".into(),
            },
        },
        Cmd::Annotation {
            action: AnnotationCmd::Rm { id: 1 },
        },
        Cmd::Annotation {
            action: AnnotationCmd::Resolve { id: 1 },
        },
    ];
    let mut seen = vec![false; nle_core::action::SLOTS];
    for cmd in &cmds {
        let a = to_action(cmd)
            .unwrap_or_else(|| panic!("{cmd:?} is an edit command"))
            .unwrap_or_else(|e| panic!("{cmd:?}: {e}"));
        let s = a.slot();
        assert!(!seen[s], "{cmd:?} duplicates slot {s}");
        seen[s] = true;
    }
    assert!(seen.iter().all(|&s| s), "CLI-unreachable actions: {seen:?}");
}

#[test]
fn cli_flags_map_to_the_expected_action() {
    let cmd = Cmd::Delete {
        at: Some("1.5".into()),
        clip: None,
        seg: None,
        from_seg: None,
        to_seg: None,
        track: 2,
        ripple: true,
    };
    assert_eq!(
        to_action(&cmd).unwrap().unwrap(),
        Action::Delete {
            track: 1,
            target: Target::At(1.5),
            ripple: true,
        }
    );
    // --dur resolves against the project's frame rate at run time.
    let cmd = Cmd::Gap {
        at: "0".into(),
        frames: None,
        dur: Some("2".into()),
        track: 1,
    };
    assert_eq!(
        to_action(&cmd).unwrap().unwrap(),
        Action::InsertGap {
            track: 0,
            at: 0.0,
            len: GapLen::Seconds(2.0),
        }
    );
    let cmd = Cmd::Annotation {
        action: AnnotationCmd::Add {
            text: Some("range".into()),
            asset: None,
            group: None,
            time: None,
            timeline: true,
            at: Some("1".into()),
            to: Some("2".into()),
            track: 1,
            marker: None,
            expect: None,
            tolerance_frames: None,
            max_move: None,
            no_hold_size: false,
            margin: None,
            min_coverage: None,
            transcript: None,
            product: None,
            label: None,
            subject_id: None,
            min_confidence: None,
            black: false,
            min_frames: None,
        },
    };
    assert_eq!(
        to_action(&cmd).unwrap().unwrap(),
        Action::AnnotationAddAt {
            track: 0,
            at: 1.0,
            to: Some(2.0),
            kind: nle_core::AnnotationKind::Note {
                text: "range".into(),
            },
        }
    );
    // A trim's `--clip`/`--seg` is a stable target beside the `--at` edge.
    let cmd = Cmd::TrimIn {
        at: "2".into(),
        track: 1,
        ripple: false,
        clip: Some(3),
        seg: None,
    };
    assert_eq!(
        to_action(&cmd).unwrap().unwrap(),
        Action::TrimIn {
            track: 0,
            at: 2.0,
            ripple: false,
            target: Some(nle_core::TrimTarget::Clip(3)),
        }
    );
    let cmd = Cmd::TrimOut {
        at: "1".into(),
        track: 1,
        ripple: true,
        clip: Some(3),
        seg: Some(0),
    };
    assert!(
        to_action(&cmd).unwrap().is_err(),
        "both trim selectors are refused"
    );

    // Conflicting addressing is refused, not silently picked.
    let cmd = Cmd::Yank {
        at: Some("1".into()),
        clip: Some(3),
        seg: None,
        from_seg: None,
        to_seg: None,
        track: 1,
    };
    assert!(to_action(&cmd).unwrap().is_err());

    let cmd = Cmd::Delete {
        at: None,
        clip: None,
        seg: None,
        from_seg: Some(1),
        to_seg: Some(2),
        track: 2,
        ripple: false,
    };
    assert_eq!(
        to_action(&cmd).unwrap().unwrap(),
        Action::DeleteRange {
            track: 1,
            start: 1,
            end: 2,
        }
    );
    let cmd = Cmd::Paste {
        at: "1.5".into(),
        track: 2,
        ripple: false,
        range: true,
    };
    assert_eq!(
        to_action(&cmd).unwrap().unwrap(),
        Action::PasteRange { track: 1, at: 1.5 }
    );
    // Range forms reject mixed addressing and redundant ripple.
    let cmd = Cmd::Delete {
        at: Some("1".into()),
        clip: None,
        seg: None,
        from_seg: Some(0),
        to_seg: Some(1),
        track: 1,
        ripple: false,
    };
    assert!(to_action(&cmd).unwrap().is_err());
    let cmd = Cmd::Paste {
        at: "1".into(),
        track: 1,
        ripple: true,
        range: true,
    };
    assert!(to_action(&cmd).unwrap().is_err());
}

/// A CLI edit records history — `nile undo` undoes it, and the
/// playhead attribution comes back with the entry.
/// Gap lengths are validated with our own message (a negative or zero
/// length used to fall through to "shorter than one frame").
#[test]
fn gap_lengths_are_validated_with_a_clear_message() {
    let gap = |frames: Option<i64>, dur: Option<&str>| {
        to_action(&Cmd::Gap {
            at: "1".into(),
            frames,
            dur: dur.map(String::from),
            track: 1,
        })
        .unwrap()
    };
    assert!(
        gap(Some(0), None)
            .unwrap_err()
            .contains("at least one frame")
    );
    assert!(
        gap(Some(-5), None)
            .unwrap_err()
            .contains("at least one frame")
    );
    assert!(
        gap(None, Some("-2"))
            .unwrap_err()
            .contains("positive length")
    );
    assert!(gap(Some(3), None).is_ok());
}

/// A transition length must be positive, with our own message (a zero or
/// negative value used to fall through to "shorter than one frame").
#[test]
fn transition_lengths_are_validated_with_a_clear_message() {
    let transition = |frames: Option<i64>, dur: Option<&str>| {
        to_action(&Cmd::Transition {
            kind: None,
            at: "2".into(),
            frames,
            dur: dur.map(String::from),
            percent: None,
            track: 1,
        })
        .unwrap()
    };
    for err in [
        transition(Some(0), None).unwrap_err(),
        transition(Some(-5), None).unwrap_err(),
        transition(None, Some("0")).unwrap_err(),
        transition(None, Some("-1")).unwrap_err(),
    ] {
        assert!(err.contains("must be positive"), "{err}");
    }
    assert!(transition(Some(3), None).is_ok());
    assert!(transition(None, Some("0.5")).is_ok());
}

/// A negative `--to` is real (an edge reaching back past time 0) and
/// must survive clap into the action; other negatives get our own
/// error, not clap's "unexpected argument '-1'".
#[test]
fn negative_times_reach_the_action() {
    let cmd = Cmd::Extend {
        clip: None,
        seg: Some(1),
        at: None,
        edge: "in".into(),
        to: "-2".into(),
        track: 1,
        ripple: false,
    };
    assert_eq!(
        to_action(&cmd).unwrap().unwrap(),
        Action::Extend {
            track: 0,
            target: Target::Segment(1),
            edge: Edge::In,
            to: -2.0,
            ripple: false,
        }
    );
}
