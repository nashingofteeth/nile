use super::*;
use std::ffi::OsString;

use nle_core::{Edge, GapLen, TransitionKind, TransitionLen};

/// Run one CLI action argv through the same path `main` uses: clap for the
/// surface, then `catalog_action` for the semantics. A new `Action` variant
/// without a CLI spelling (and a shared-grammar parse) fails the coverage
/// test below.
fn try_act(args: &[&str]) -> Result<Action, String> {
    let mut argv = vec![OsString::from("nile")];
    argv.extend(args.iter().map(OsString::from));
    let cli =
        Cli::try_parse_from(argv.clone()).unwrap_or_else(|e| panic!("clap refused {args:?}: {e}"));
    catalog_action(&cli, &argv)
}

fn act(args: &[&str]) -> Action {
    try_act(args).unwrap_or_else(|e| panic!("{args:?}: {e}"))
}

/// Every catalog action is reachable from the CLI through the shared `:cmd`
/// grammar (or the two typed adapters). A new `Action` variant without a CLI
/// spelling fails this.
#[test]
fn every_action_is_reachable_from_the_cli() {
    let argvs: &[&[&str]] = &[
        &["trim-in", "--at", "1"],
        &["trim-out", "--at", "1"],
        &["split", "--at", "1"],
        &["split-all", "--at", "1"],
        &["gap", "--at", "1", "--frames", "3"],
        &["delete", "--at", "1"],
        &["delete", "--from-seg", "1", "--to-seg", "2"],
        &["yank", "--at", "1"],
        &["yank", "--from-seg", "1", "--to-seg", "2"],
        &["paste", "--at", "1"],
        &["paste", "--at", "1", "--range"],
        &["speed", "1", "2"],
        &["extend", "--clip", "1", "--edge", "in", "--to", "2"],
        &["purge-stumps"],
        &["track", "add", "video"],
        &["track", "mute"],
        &["track", "sync", "2", "off"],
        &["track", "rm", "1"],
        &["media", "rm", "1"],
        &["undo"],
        &["redo"],
        &["transition", "--at", "1", "--frames", "3"],
        &["effect", "crop", "--clip", "1"],
        &[
            "effect", "crop", "--clip", "1", "--x", "10", "--w", "90", "--at", "1",
        ],
        &["effect", "rm", "--clip", "1", "--index", "0"],
        &["effect", "clear", "--clip", "1"],
        &["annotation", "add", "hi", "--asset", "1", "--time", "0"],
        &["annotation", "add", "pin", "--timeline", "--at", "1"],
        &[
            "annotation",
            "add",
            "--timeline",
            "--at",
            "1",
            "--marker",
            "Intro",
        ],
        &["annotation", "retitle", "1", "Intro"],
        &["annotation", "rm", "1"],
        &["annotation", "resolve", "1"],
        &["text", "add", "Hello", "--at", "1", "--dur", "2"],
        &["text", "set", "New", "--clip", "1"],
        &["adjustment", "add", "--at", "1", "--dur", "2"],
        &[
            "annotation",
            "retarget",
            "1",
            "--anchor",
            "{\"on\":\"sequence\",\"time\":\"0/1\"}",
        ],
        &[
            "replace-range",
            "--at",
            "1",
            "--to",
            "2",
            "--segments",
            "[{\"Gap\":{\"duration\":\"1/1\"}}]",
        ],
        &[
            "add-linked",
            "--track",
            "1",
            "--audio-track",
            "2",
            "--at",
            "1",
            "--video",
            r#"{"Clip":{"id":0,"asset":1,"asset_in":"0/1","asset_out":"2/1","speed":"1/1","effects":[]}}"#,
            "--audio",
            r#"{"Clip":{"id":0,"asset":1,"asset_in":"0/1","asset_out":"2/1","speed":"1/1","effects":[]}}"#,
        ],
        &["link", "1", "2"],
        &["unlink", "--clip", "1"],
    ];
    let mut seen = vec![false; nle_core::action::SLOTS];
    for args in argvs {
        let a = act(args);
        let s = a.slot();
        assert!(!seen[s], "{args:?} duplicates slot {s}");
        seen[s] = true;
    }
    assert!(seen.iter().all(|&s| s), "CLI-unreachable actions: {seen:?}");
}

#[test]
fn cli_flags_map_to_the_expected_action() {
    assert_eq!(
        act(&["delete", "--at", "1.5", "--track", "2", "--ripple"]),
        Action::Delete {
            track: 1,
            target: Target::At(1.5),
            ripple: true,
        }
    );
    // --dur resolves against the project's frame rate at run time.
    assert_eq!(
        act(&["gap", "--at", "0", "--dur", "2"]),
        Action::InsertGap {
            track: 0,
            at: 0.0,
            len: GapLen::Seconds(2.0),
        }
    );
    assert_eq!(
        act(&[
            "annotation",
            "add",
            "range",
            "--timeline",
            "--at",
            "1",
            "--to",
            "2"
        ]),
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
    assert_eq!(
        act(&["trim-in", "--at", "2", "--clip", "3"]),
        Action::TrimIn {
            track: 0,
            at: 2.0,
            ripple: false,
            target: Some(nle_core::TrimTarget::Clip(3)),
        }
    );
    assert_eq!(
        act(&["trim-out", "--at", "1", "--seg", "0", "--ripple"]),
        Action::TrimOut {
            track: 0,
            at: 1.0,
            ripple: true,
            target: Some(nle_core::TrimTarget::Segment(0)),
        }
    );
    // Clap's `conflicts_with` refuses both selectors before parsing.
    let both = ["nile", "trim-out", "--at", "1", "--clip", "3", "--seg", "0"]
        .into_iter()
        .map(OsString::from);
    assert!(Cli::try_parse_from(both).is_err());

    // Conflicting addressing is refused, not silently picked.
    assert!(try_act(&["yank", "--at", "1", "--clip", "3"]).is_err());
    assert_eq!(
        act(&["delete", "--from-seg", "1", "--to-seg", "2", "--track", "2"]),
        Action::DeleteRange {
            track: 1,
            start: 1,
            end: 2,
            ripple: true,
        }
    );
    assert_eq!(
        act(&[
            "delete",
            "--from-seg",
            "1",
            "--to-seg",
            "2",
            "--track",
            "2",
            "--lift"
        ]),
        Action::DeleteRange {
            track: 1,
            start: 1,
            end: 2,
            ripple: false,
        }
    );
    assert_eq!(
        act(&["paste", "--at", "1.5", "--track", "2", "--range"]),
        Action::PasteRange { track: 1, at: 1.5 }
    );
    // Range forms reject mixed addressing and redundant ripple.
    assert!(try_act(&["delete", "--at", "1", "--from-seg", "0", "--to-seg", "1"]).is_err());
    assert!(try_act(&["paste", "--at", "1", "--ripple", "--range"]).is_err());
}

/// Gap lengths are validated with our own message (a negative or zero
/// length used to fall through to "shorter than one frame").
#[test]
fn gap_lengths_are_validated_with_a_clear_message() {
    let gap = |args: &[&str]| try_act(args);
    assert!(
        gap(&["gap", "--at", "1", "--frames", "0"])
            .unwrap_err()
            .contains("at least one frame")
    );
    assert!(
        gap(&["gap", "--at", "1", "--frames", "-5"])
            .unwrap_err()
            .contains("at least one frame")
    );
    assert!(
        gap(&["gap", "--at", "1", "--dur", "-2"])
            .unwrap_err()
            .contains("positive length")
    );
    assert!(gap(&["gap", "--at", "1", "--frames", "3"]).is_ok());
}

/// A transition length must be positive, with our own message (a zero or
/// negative value used to fall through to "shorter than one frame").
#[test]
fn transition_lengths_are_validated_with_a_clear_message() {
    for args in [
        &["transition", "--at", "2", "--frames", "0"][..],
        &["transition", "--at", "2", "--frames", "-5"][..],
        &["transition", "--at", "2", "--dur", "0"][..],
        &["transition", "--at", "2", "--dur", "-1"][..],
    ] {
        let err = try_act(args).unwrap_err();
        assert!(err.contains("must be positive"), "{args:?}: {err}");
    }
    assert!(try_act(&["transition", "--at", "2", "--frames", "3"]).is_ok());
    assert!(try_act(&["transition", "--at", "2", "--dur", "0.5"]).is_ok());
}

/// A negative `--to` is real (an edge reaching back past time 0) and
/// must survive clap and the shared parser; other negatives get our own
/// error, not clap's "unexpected argument '-1'".
#[test]
fn negative_times_reach_the_action() {
    assert_eq!(
        act(&["extend", "--seg", "1", "--edge", "in", "--to", "-2"]),
        Action::Extend {
            track: 0,
            target: Target::Segment(1),
            edge: Edge::In,
            to: -2.0,
            ripple: false,
        }
    );
}

/// The global `--project` may sit before or after the verb; the shared grammar
/// must never see it (it has no project flag of its own).
#[test]
fn the_global_project_flag_is_stripped_before_the_shared_grammar() {
    let argv = |args: &[&str]| -> Vec<OsString> {
        let mut full = vec![OsString::from("nile")];
        full.extend(args.iter().map(OsString::from));
        full
    };
    let split = Action::Split { track: 0, at: 1.0 };
    assert_eq!(
        shared_action(&argv(&["--project", "p.json", "split", "--at", "1"])).unwrap(),
        split
    );
    assert_eq!(
        shared_action(&argv(&["split", "--at", "1", "-p", "p.json"])).unwrap(),
        split
    );
}

/// `--` ends flag parsing; the rest is positional (the shell's own
/// sentinel), including a token that looks like the global project flag.
#[test]
fn a_double_dash_switches_the_shared_grammar_to_positionals() {
    assert_eq!(
        act(&["annotation", "retitle", "1", "--", "Intro"]),
        Action::AnnotationRetitle {
            id: 1,
            text: "Intro".into(),
        }
    );
    // `-pfoo` after `--` is note text, not `--project` (F04.1).
    assert_eq!(
        act(&["annotation", "retitle", "1", "--", "-pfoo"]),
        Action::AnnotationRetitle {
            id: 1,
            text: "-pfoo".into(),
        }
    );
}

#[test]
fn transition_lengths_accept_cli_numbers() {
    assert_eq!(
        act(&["transition", "--at", "1", "--percent", "1e3"]),
        Action::Transition {
            track: 0,
            at: 1.0,
            kind: None,
            len: Some(TransitionLen::Percent(1000.0)),
        }
    );
    // The branch's stage-1 rule refuses a negative length in the shared
    // grammar, so the CLI matches `:cmd` and the wire refusal.
    assert!(try_act(&["transition", "--at", "1", "--frames", "-1"]).is_err());
}

#[test]
fn transition_dip_color_is_validated_at_parse_time() {
    let kind = |args: &[&str]| match act(args) {
        Action::Transition { kind, .. } => kind.expect("explicit kind"),
        other => panic!("expected a transition, got {other:?}"),
    };
    assert_eq!(
        kind(&["transition", "dip", "--at", "1"]),
        TransitionKind::Dip {
            color: nle_core::timeline::Rgb::WHITE
        }
    );
    assert_eq!(
        kind(&["transition", "dip", "--color", "black", "--at", "1"]),
        TransitionKind::Dip {
            color: nle_core::timeline::Rgb::BLACK
        }
    );
    let err = try_act(&["transition", "dip", "--color", "red", "--at", "1"]).unwrap_err();
    assert!(
        err.contains("--color expects white, black, or #rrggbb"),
        "{err}"
    );
    assert!(try_act(&["transition", "fade", "--color", "white", "--at", "1"]).is_err());
}

#[test]
fn effect_at_keys_every_effect_kind_through_the_cli() {
    use nle_core::action::EffectKeyParams;
    let key = |args: &[&str]| match act(args) {
        Action::EffectKey { params, ease, .. } => (params, ease),
        other => panic!("{args:?} parsed as {other:?}"),
    };
    assert_eq!(
        key(&[
            "effect", "crop", "--clip", "1", "--at", "1", "--x", "10", "--w", "90"
        ]),
        (
            EffectKeyParams::Crop {
                x: 10.0,
                y: 0.0,
                w: 90.0,
                h: 100.0,
            },
            nle_core::timeline::Ease::Linear,
        )
    );
    assert_eq!(
        key(&[
            "effect",
            "scale",
            "--clip",
            "1",
            "--at",
            "1",
            "--w",
            "50",
            "--h",
            "75",
            "--ease",
            "smoothstep",
        ]),
        (
            EffectKeyParams::Scale { w: 50.0, h: 75.0 },
            nle_core::timeline::Ease::Smoothstep,
        )
    );
    assert_eq!(
        key(&[
            "effect", "offset", "--clip", "1", "--at", "1", "--x", "10", "--y", "-5"
        ]),
        (
            EffectKeyParams::Offset { x: 10.0, y: -5.0 },
            nle_core::timeline::Ease::Linear,
        )
    );
    assert_eq!(
        key(&[
            "effect",
            "eq",
            "--clip",
            "1",
            "--at",
            "1",
            "--brightness",
            "0.5"
        ]),
        (
            EffectKeyParams::Eq {
                brightness: 0.5,
                contrast: 1.0,
                saturation: 1.0,
                temperature: 6500.0,
                tint: 0.0,
                highlights: 0.0,
                shadows: 0.0,
            },
            nle_core::timeline::Ease::Linear,
        )
    );
    assert_eq!(
        key(&[
            "effect", "lut", "--clip", "1", "--at", "1", "--path", "a.cube"
        ]),
        (
            EffectKeyParams::Lut {
                path: "a.cube".into()
            },
            nle_core::timeline::Ease::Linear,
        )
    );
    // An empty LUT path is refused by the shared parser, not stored.
    assert!(try_act(&["effect", "lut", "--clip", "1", "--at", "1", "--path", " "]).is_err());
}
