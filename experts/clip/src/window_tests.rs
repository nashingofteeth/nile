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
