use super::tests::{candidate, case, case_cat, project};
use super::*;
use nle_core::Seconds;

#[test]
fn timing_notes_trim_the_window() {
    let corrections = corrections_from_cases(
        &project(),
        Some(1),
        &[
            case_cat("a", "timing", "start with the leaf", "timeline", 12_000.0),
            case_cat("b", "timing", "trim the end here", "timeline", 18_000.0),
        ],
        1,
    );
    assert_eq!(corrections.windows.len(), 1);
    assert_eq!(corrections.windows[0].start, Some(12.0));
    assert_eq!(corrections.windows[0].end, Some(18.0));
    assert_eq!(corrections.windows[0].sources, vec!["a", "b"]);
}

#[test]
fn a_timing_start_with_the_speaker_is_a_window_not_a_pin() {
    let corrections = corrections_from_cases(
        &project(),
        Some(1),
        &[case_cat(
            "a",
            "timing",
            "start with the speaker",
            "timeline",
            12_000.0,
        )],
        1,
    );
    assert!(corrections.pins.is_empty());
    assert_eq!(corrections.windows[0].start, Some(12.0));
}

#[test]
fn a_start_on_cam_note_is_a_pin_not_a_window() {
    let corrections = corrections_from_cases(
        &project(),
        Some(1),
        &[case("a", "start on cam 2", "timeline", 12_000.0)],
        1,
    );
    assert!(corrections.windows.is_empty());
    assert_eq!(corrections.pins.len(), 1);
}

#[test]
fn conflicting_timing_cues_stay_unresolved() {
    let corrections = corrections_from_cases(
        &project(),
        Some(1),
        &[
            case_cat(
                "a",
                "timing",
                "start with the leaf and end early",
                "timeline",
                12_000.0,
            ),
            case_cat(
                "b",
                "timing",
                "start with the leaf but cut off",
                "timeline",
                13_000.0,
            ),
        ],
        1,
    );
    assert!(corrections.windows.is_empty());
    assert_eq!(corrections.unresolved, vec!["timing"]);
}

#[test]
fn the_window_trims_the_candidate_but_never_below_a_frame() {
    let window = Corrections {
        windows: vec![Window {
            asset: None,
            start: Some(12.0),
            end: Some(18.0),
            sequence: None,
            sources: Vec::new(),
        }],
        ..Corrections::default()
    };
    let mut trimmed = candidate();
    adjust_candidate(&project(), &mut trimmed, &window);
    assert_eq!(trimmed.start, Seconds::from_integer(12));
    assert_eq!(trimmed.end, Seconds::from_integer(18));

    let tiny = Corrections {
        windows: vec![Window {
            asset: None,
            start: Some(10.0),
            end: Some(10.01),
            sequence: None,
            sources: Vec::new(),
        }],
        ..Corrections::default()
    };
    let mut untouched = candidate();
    adjust_candidate(&project(), &mut untouched, &tiny);
    assert_eq!(untouched.start, candidate().start);
    assert_eq!(untouched.end, candidate().end);
}

#[test]
fn a_cut_off_note_extends_from_the_phrase_end() {
    let corrections = corrections_from_cases(
        &project(),
        Some(1),
        &[case_cat(
            "a",
            "timing",
            "the line is cut off",
            "timeline",
            19_000.0,
        )],
        1,
    );
    assert!(corrections.windows.is_empty());
    assert_eq!(corrections.cutoffs.len(), 1);
    assert_eq!(corrections.cutoffs[0].at, 19.0);

    let mut candidate = candidate();
    candidate.words = vec![nle_core::Word {
        text: "sentence".into(),
        start: Seconds::from_integer(18),
        end: Seconds::new(41, 2),
    }];
    adjust_candidate(&project(), &mut candidate, &corrections);
    assert_eq!(
        candidate.end,
        Seconds::new(41, 2),
        "extended to the word end"
    );
}

#[test]
fn an_ends_early_note_extends_not_unresolved() {
    let corrections = corrections_from_cases(
        &project(),
        Some(1),
        &[case_cat(
            "a",
            "timing",
            "the line ends early",
            "timeline",
            19_000.0,
        )],
        1,
    );
    assert!(corrections.windows.is_empty());
    assert_eq!(corrections.cutoffs.len(), 1);
    assert!(corrections.unresolved.is_empty());
}

#[test]
fn a_cutoff_from_another_asset_is_not_applied() {
    let corrections = Corrections {
        cutoffs: vec![Cutoff {
            at: 19.0,
            asset: Some(2),
            sequence: Some(1),
            sources: Vec::new(),
        }],
        ..Corrections::default()
    };
    let mut candidate = candidate();
    candidate.words = vec![nle_core::Word {
        text: "sentence".into(),
        start: Seconds::from_integer(18),
        end: Seconds::new(41, 2),
    }];
    adjust_candidate(&project(), &mut candidate, &corrections);
    assert_eq!(candidate.end, Seconds::from_integer(20));
}

#[test]
fn a_cutoff_for_another_asset_leaves_a_non_grid_candidate_alone() {
    let mut candidate = candidate();
    candidate.start = Seconds::new(253, 25);
    candidate.end = Seconds::new(999, 50);
    let corrections = Corrections {
        cutoffs: vec![Cutoff {
            at: 21.0,
            asset: Some(2),
            sequence: Some(1),
            sources: Vec::new(),
        }],
        ..Corrections::default()
    };
    adjust_candidate(&project(), &mut candidate, &corrections);
    assert_eq!(candidate.start, Seconds::new(253, 25));
    assert_eq!(candidate.end, Seconds::new(999, 50));
}

#[test]
fn a_not_cut_off_note_does_not_extend() {
    let corrections = corrections_from_cases(
        &project(),
        Some(1),
        &[
            case_cat(
                "a",
                "timing",
                "the line is not cut off",
                "timeline",
                19_000.0,
            ),
            case_cat(
                "b",
                "timing",
                "the line isn't clipped",
                "timeline",
                19_000.0,
            ),
            case_cat("c", "other", "the mic is clipped", "timeline", 19_000.0),
        ],
        1,
    );
    assert!(corrections.cutoffs.is_empty());
    assert_eq!(corrections.unresolved, vec!["other", "timing"]);
}

#[test]
fn a_cutoff_does_not_undo_an_explicit_end_trim() {
    let corrections = Corrections {
        windows: vec![Window {
            asset: None,
            start: None,
            end: Some(18.0),
            sequence: Some(1),
            sources: Vec::new(),
        }],
        cutoffs: vec![Cutoff {
            at: 19.0,
            asset: None,
            sequence: Some(1),
            sources: Vec::new(),
        }],
        ..Corrections::default()
    };
    let mut candidate = candidate();
    candidate.words = vec![nle_core::Word {
        text: "sentence".into(),
        start: Seconds::from_integer(18),
        end: Seconds::new(41, 2),
    }];
    adjust_candidate(&project(), &mut candidate, &corrections);
    assert_eq!(candidate.end, Seconds::from_integer(18));
}

#[test]
fn negated_cut_off_does_not_extend() {
    let corrections = corrections_from_cases(
        &project(),
        Some(1),
        &[case_cat(
            "a",
            "timing",
            "don't cut off the ending",
            "timeline",
            19_000.0,
        )],
        1,
    );
    assert!(corrections.cutoffs.is_empty());
    assert_eq!(corrections.unresolved, vec!["timing"]);
}

#[test]
fn a_crop_category_note_is_not_a_window() {
    let corrections = corrections_from_cases(
        &project(),
        Some(1),
        &[case_cat(
            "a",
            "crop",
            "trim the end a little",
            "timeline",
            12_000.0,
        )],
        1,
    );
    assert!(corrections.windows.is_empty());
    assert_eq!(corrections.unresolved, vec!["crop"]);
}

#[test]
fn a_negated_timing_cue_is_unresolved() {
    let corrections = corrections_from_cases(
        &project(),
        Some(1),
        &[
            case_cat("a", "timing", "don't trim the end", "timeline", 12_000.0),
            case_cat(
                "b",
                "timing",
                "don't open with the intro",
                "timeline",
                13_000.0,
            ),
        ],
        1,
    );
    assert!(corrections.windows.is_empty());
    assert_eq!(corrections.unresolved, vec!["timing"]);
}

#[test]
fn a_start_note_before_the_window_extends_it() {
    let window = Corrections {
        windows: vec![Window {
            asset: None,
            start: Some(8.0),
            end: None,
            sequence: None,
            sources: Vec::new(),
        }],
        ..Corrections::default()
    };
    let mut trimmed = candidate();
    adjust_candidate(&project(), &mut trimmed, &window);
    assert_eq!(trimmed.start, Seconds::from_integer(8));
    assert_eq!(trimmed.end, Seconds::from_integer(20));
}

#[test]
fn a_window_on_another_asset_is_not_applied() {
    let window = Corrections {
        windows: vec![Window {
            asset: Some(2),
            start: Some(12.0),
            end: None,
            sequence: None,
            sources: Vec::new(),
        }],
        ..Corrections::default()
    };
    let mut untouched = candidate();
    adjust_candidate(&project(), &mut untouched, &window);
    assert_eq!(untouched.start, candidate().start);
}

#[test]
fn a_sequence_window_wins_over_a_global_one() {
    let window = Corrections {
        windows: vec![
            Window {
                asset: None,
                start: Some(11.0),
                end: None,
                sequence: None,
                sources: Vec::new(),
            },
            Window {
                asset: None,
                start: Some(14.0),
                end: None,
                sequence: Some(1),
                sources: Vec::new(),
            },
        ],
        ..Corrections::default()
    };
    let mut trimmed = candidate();
    adjust_candidate(&project(), &mut trimmed, &window);
    assert_eq!(trimmed.start, Seconds::from_integer(14));
}

#[test]
fn a_trimmed_window_drops_words_outside_it() {
    let mut candidate = candidate();
    candidate.words = vec![
        nle_core::Word {
            text: "early".into(),
            start: Seconds::from_integer(9),
            end: Seconds::from_integer(10),
        },
        nle_core::Word {
            text: "inside".into(),
            start: Seconds::from_integer(12),
            end: Seconds::from_integer(13),
        },
        nle_core::Word {
            text: "late".into(),
            start: Seconds::from_integer(20),
            end: Seconds::from_integer(21),
        },
    ];
    let window = Corrections {
        windows: vec![Window {
            asset: None,
            start: Some(12.0),
            end: Some(18.0),
            sequence: None,
            sources: Vec::new(),
        }],
        ..Corrections::default()
    };
    adjust_candidate(&project(), &mut candidate, &window);
    assert_eq!(
        candidate
            .words
            .iter()
            .map(|word| word.text.as_str())
            .collect::<Vec<_>>(),
        vec!["inside"]
    );

    candidate.words = vec![nle_core::Word {
        text: "outside".into(),
        start: Seconds::from_integer(9),
        end: Seconds::from_integer(10),
    }];
    adjust_candidate(&project(), &mut candidate, &window);
    assert!(candidate.words.is_empty());
}

#[test]
fn a_trimmed_window_refreshes_the_rationale() {
    let mut candidate = candidate();
    candidate.source = crate::candidate::CandidateSource::Deterministic;
    candidate.words = vec![nle_core::Word {
        text: "inside".into(),
        start: Seconds::from_integer(12),
        end: Seconds::from_integer(13),
    }];
    candidate.rationale = "old 10–20 s".into();
    let window = Corrections {
        windows: vec![Window {
            asset: None,
            start: Some(12.0),
            end: Some(18.0),
            sequence: None,
            sources: Vec::new(),
        }],
        ..Corrections::default()
    };
    adjust_candidate(&project(), &mut candidate, &window);
    assert!(
        candidate.rationale.contains("12"),
        "{}",
        candidate.rationale
    );
    assert!(
        !candidate.rationale.contains("10–20"),
        "{}",
        candidate.rationale
    );
}

#[test]
fn writes_keep_another_sequences_window() {
    let mut file = Corrections {
        windows: vec![Window {
            asset: None,
            start: Some(10.0),
            end: Some(20.0),
            sequence: Some(1),
            sources: vec!["a".into()],
        }],
        ..Corrections::default()
    };
    merge_corrections(
        &mut file,
        Corrections {
            sequence: Some(2),
            windows: vec![Window {
                asset: None,
                start: Some(30.0),
                end: Some(40.0),
                sequence: Some(2),
                sources: vec!["b".into()],
            }],
            ..Corrections::default()
        },
    );
    assert_eq!(file.windows.len(), 2);
}

#[test]
fn a_derived_sequences_window_applies_to_the_active_source() {
    let mut project = project();
    let mut derived = project.active_sequence().clone();
    derived.id = 2;
    derived.name = "clip 9x16".into();
    derived.origin = nle_core::SequenceOrigin::Derived {
        from: 1,
        spec: serde_json::json!({}),
    };
    project.sequences.push(derived);
    let corrections = Corrections {
        windows: vec![Window {
            asset: Some(1),
            start: Some(8.0),
            end: None,
            sequence: Some(2),
            sources: Vec::new(),
        }],
        ..Corrections::default()
    };
    let mut trimmed = candidate();
    adjust_candidate(&project, &mut trimmed, &corrections);
    assert_eq!(trimmed.start, Seconds::from_integer(8));
    assert_eq!(trimmed.end, candidate().end);
}

#[test]
fn a_window_from_another_sequence_is_ignored() {
    let corrections = Corrections {
        windows: vec![Window {
            asset: None,
            start: Some(12.0),
            end: None,
            sequence: Some(2),
            sources: Vec::new(),
        }],
        ..Corrections::default()
    };
    let mut untouched = candidate();
    adjust_candidate(&project(), &mut untouched, &corrections);
    assert_eq!(untouched.start, candidate().start);
}
