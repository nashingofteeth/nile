use super::*;

/// Parse one argv through clap, without requiring it to be an action.
fn try_clap(argv: &[&str]) -> Result<Cli, clap::Error> {
    let mut full = vec!["nile"];
    full.extend_from_slice(argv);
    Cli::try_parse_from(&full)
}

/// A clap-valid command whose `to_action` mapping refuses it.
fn action_error(argv: &[&str]) -> String {
    let cli = try_clap(argv).unwrap_or_else(|e| panic!("clap {argv:?}: {e}"));
    to_action(&cli.command)
        .unwrap_or_else(|| panic!("{argv:?} is not an edit command"))
        .unwrap_err()
}

/// `--expect` is one grammar for six checks: the clap spelling and the
/// shared `ExpectArgs` mapping must land on the model's payload, taking
/// the core defaults for an omitted flag.
#[test]
fn expect_checks_parse_and_take_the_core_defaults() {
    let expectation = |argv: &[&str]| match clap_action(argv) {
        Action::AnnotationAddAt {
            kind: nle_core::AnnotationKind::Expectation { expect },
            ..
        } => expect,
        other => panic!("{argv:?} parsed as {other:?}"),
    };

    assert_eq!(
        expectation(&[
            "annotation",
            "add",
            "--expect",
            "cam",
            "--timeline",
            "--at",
            "1",
            "--asset",
            "2",
        ]),
        nle_core::Expectation::Cam {
            asset: Some(2),
            group: None,
            tolerance_frames: 0,
        }
    );
    assert_eq!(
        expectation(&[
            "annotation",
            "add",
            "--expect",
            "cam",
            "--timeline",
            "--at",
            "1",
            "--group",
            "3",
            "--tolerance-frames",
            "4",
        ]),
        nle_core::Expectation::Cam {
            asset: None,
            group: Some(3),
            tolerance_frames: 4,
        }
    );
    assert_eq!(
        expectation(&[
            "annotation",
            "add",
            "--expect",
            "crop-stable",
            "--timeline",
            "--at",
            "1",
        ]),
        nle_core::Expectation::CropStable {
            max_move_pct_per_sec: 25.0,
            hold_size: true,
        }
    );
    assert_eq!(
        expectation(&[
            "annotation",
            "add",
            "--expect",
            "crop-stable",
            "--timeline",
            "--at",
            "1",
            "--max-move",
            "10",
            "--no-hold-size",
        ]),
        nle_core::Expectation::CropStable {
            max_move_pct_per_sec: 10.0,
            hold_size: false,
        }
    );
    assert_eq!(
        expectation(&[
            "annotation",
            "add",
            "--expect",
            "work-in-frame",
            "--timeline",
            "--at",
            "1",
        ]),
        nle_core::Expectation::WorkInFrame { margin_pct: 5.0 }
    );
    assert_eq!(
        expectation(&[
            "annotation",
            "add",
            "--expect",
            "words-complete",
            "--timeline",
            "--at",
            "1",
        ]),
        nle_core::Expectation::WordsComplete {
            min_coverage: 1.0,
            transcript: None,
        }
    );
    assert_eq!(
        expectation(&[
            "annotation",
            "add",
            "--expect",
            "absent",
            "--timeline",
            "--at",
            "1",
            "--black",
        ]),
        nle_core::Expectation::Absent {
            asset: None,
            group: None,
            black: true,
            tolerance_frames: 0,
        }
    );
    assert_eq!(
        expectation(&[
            "annotation",
            "add",
            "--expect",
            "no-sliver",
            "--timeline",
            "--at",
            "1",
            "--asset",
            "1",
        ]),
        nle_core::Expectation::NoSliver {
            min_frames: 2,
            asset: Some(1),
        }
    );
    // `--to` makes the expectation a range, exactly like a note.
    match clap_action(&[
        "annotation",
        "add",
        "--expect",
        "cam",
        "--timeline",
        "--at",
        "1",
        "--to",
        "2",
        "--asset",
        "1",
    ]) {
        Action::AnnotationAddAt { at, to, .. } => {
            assert_eq!(at, 1.0);
            assert_eq!(to, Some(2.0));
        }
        other => panic!("expect range parsed as {other:?}"),
    }
}

/// `--marker [TEXT]` writes an existing `Marker` at a timeline point or
/// range; its title is optional and its flags do not drift into note/check
/// territory.
#[test]
fn annotation_markers_take_a_title_and_a_range() {
    let marker = |argv: &[&str]| match clap_action(argv) {
        Action::AnnotationAddSequence {
            kind: nle_core::AnnotationKind::Marker { text },
            ..
        }
        | Action::AnnotationAddAt {
            kind: nle_core::AnnotationKind::Marker { text },
            ..
        } => text,
        other => panic!("{argv:?} parsed as {other:?}"),
    };
    assert_eq!(
        clap_action(&["annotation", "add", "--marker", "--timeline", "--at", "2",]),
        Action::AnnotationAddSequence {
            at: 2.0,
            kind: nle_core::AnnotationKind::Marker { text: None },
        }
    );
    assert_eq!(
        marker(&[
            "annotation",
            "add",
            "--marker",
            "Intro",
            "--timeline",
            "--at",
            "2",
        ]),
        Some("Intro".to_string())
    );
    match clap_action(&[
        "annotation",
        "add",
        "--marker",
        "cold open",
        "--timeline",
        "--at",
        "1",
        "--to",
        "2",
        "--track",
        "2",
    ]) {
        Action::AnnotationAddAt {
            track,
            at,
            to,
            kind: nle_core::AnnotationKind::Marker { text },
        } => {
            assert_eq!(track, 1);
            assert_eq!((at, to), (1.0, Some(2.0)));
            assert_eq!(text.as_deref(), Some("cold open"));
        }
        other => panic!("marker range parsed as {other:?}"),
    }
    // A title is optional, but the marker's own shape is not: it needs
    // --timeline, and it is neither a note nor a check.
    assert!(
        try_clap(&["annotation", "add", "--marker", "--at", "1"]).is_err(),
        "--marker needs --timeline"
    );
    assert!(
        try_clap(&[
            "annotation",
            "add",
            "note",
            "--marker",
            "--timeline",
            "--at",
            "1",
        ])
        .is_err(),
        "TEXT and --marker conflict"
    );
    assert!(
        try_clap(&[
            "annotation",
            "add",
            "--marker",
            "--expect",
            "cam",
            "--timeline",
            "--at",
            "1",
            "--asset",
            "1",
        ])
        .is_err(),
        "--marker and --expect conflict"
    );
}

/// A check flag belongs to one check; passing it to another (or to a
/// note) is refused instead of silently dropped.
#[test]
fn expect_flags_reject_the_wrong_check_and_the_wrong_anchor() {
    let note_with_black = Cmd::Annotation {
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
            black: true,
            min_frames: None,
        },
    };
    let err = to_action(&note_with_black).unwrap().unwrap_err();
    assert!(err.contains("--black needs --expect"), "{err}");

    let err = action_error(&[
        "annotation",
        "add",
        "--expect",
        "cam",
        "--timeline",
        "--at",
        "1",
        "--asset",
        "1",
        "--black",
    ]);
    assert!(
        err.contains("--black does not apply to the cam check"),
        "{err}"
    );

    let err = action_error(&[
        "annotation",
        "add",
        "pin",
        "--timeline",
        "--at",
        "1",
        "--asset",
        "1",
    ]);
    assert!(err.contains("cannot carry --asset"), "{err}");
}

/// clap owns the usage-level refusals (exit 2), the mapping owns the
/// rest: neither may accept a half-specified expectation.
#[test]
fn clap_maps_the_subject_in_frame_flags() {
    let action = clap_action(&[
        "annotation",
        "add",
        "--expect",
        "subject-in-frame",
        "--timeline",
        "--at",
        "1",
        "--asset",
        "1",
        "--product",
        "a1-0000000000000000",
        "--label",
        "face",
        "--subject-id",
        "spk-2",
        "--margin",
        "7",
        "--min-confidence",
        "0.5",
        "--tolerance-frames",
        "2",
    ]);
    let Action::AnnotationAddAt {
        kind: nle_core::AnnotationKind::Expectation { expect },
        ..
    } = action
    else {
        panic!("subject-in-frame parsed as {action:?}");
    };
    assert_eq!(
        expect,
        nle_core::Expectation::SubjectInFrame {
            product: "a1-0000000000000000".into(),
            asset: 1,
            label: "face".into(),
            subject_id: Some("spk-2".into()),
            margin_pct: 7.0,
            min_confidence: 0.5,
            tolerance_frames: 2,
        }
    );

    // The product and label are required, not silently empty.
    let err = action_error(&[
        "annotation",
        "add",
        "--expect",
        "subject-in-frame",
        "--timeline",
        "--at",
        "1",
        "--asset",
        "1",
        "--label",
        "face",
    ]);
    assert!(err.contains("--product"), "{err}");
}

#[test]
fn clap_refuses_text_with_expect_and_expect_without_timeline() {
    assert!(
        try_clap(&[
            "annotation",
            "add",
            "note",
            "--expect",
            "cam",
            "--timeline",
            "--at",
            "1",
            "--asset",
            "1",
        ])
        .is_err(),
        "text and --expect conflict"
    );
    assert!(
        try_clap(&[
            "annotation",
            "add",
            "--expect",
            "cam",
            "--at",
            "1",
            "--asset",
            "1",
        ])
        .is_err(),
        "--expect needs --timeline"
    );
    assert!(
        try_clap(&["annotation", "add", "--timeline", "--at", "1"]).is_err(),
        "a note still needs TEXT"
    );

    // `to_action` is also called with hand-built values; it must refuse
    // an expectation with no timeline rather than invent one.
    let cmd = Cmd::Annotation {
        action: AnnotationCmd::Add {
            text: None,
            asset: Some(1),
            group: None,
            time: None,
            timeline: false,
            at: Some("1".into()),
            to: None,
            track: 1,
            marker: None,
            expect: Some(ExpectCheck::Cam),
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
    let err = to_action(&cmd).unwrap().unwrap_err();
    assert!(err.contains("--expect needs --timeline"), "{err}");
}

/// `check` names its report with `--report`, matching the `:cmd` grammar
/// the TUI will use; a positional is not accepted.
#[test]
fn annotation_check_takes_the_report_as_a_flag() {
    assert!(
        try_clap(&[
            "annotation",
            "check",
            "--report",
            "out.mp4",
            "--sequence",
            "1",
            "--id",
            "3",
            "--json",
        ])
        .is_ok()
    );
    assert!(
        try_clap(&["annotation", "check", "out.mp4"]).is_err(),
        "the report is a --report flag, not a positional"
    );
    assert!(
        try_clap(&["annotation", "check"]).is_err(),
        "--report is required"
    );
}

/// A source note has no track, so `--track` stays inert (including a 0 the
/// old source branch never validated) rather than becoming a new refusal in
/// a refactor.
#[test]
fn a_source_note_ignores_the_track_flag() {
    assert!(matches!(
        clap_action(&[
            "annotation",
            "add",
            "note",
            "--asset",
            "1",
            "--time",
            "0",
            "--track",
            "0",
        ]),
        Action::AnnotationAdd { .. }
    ));
}

/// A timeline note names its source-flag misuse before the bad `--at` value,
/// matching the old branch order.
#[test]
fn a_timeline_note_names_the_source_flag_before_a_bad_time() {
    let message = action_error(&[
        "annotation",
        "add",
        "note",
        "--timeline",
        "--asset",
        "1",
        "--at",
        "bad",
    ]);
    assert!(message.contains("cannot carry --asset"), "{message}");
}
