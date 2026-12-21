use super::*;
use crate::miner::RawMoment;

fn lines() -> Vec<Line> {
    vec![
        Line {
            start: Seconds::from_integer(700),
            end: Seconds::from_integer(720),
            text:
                "Take two sheets of ruby crepe paper and fuse them with your iron. Then cut petals."
                    .into(),
        },
        Line {
            start: Seconds::from_integer(11),
            end: Seconds::from_integer(71),
            text: "I just need like, ugly ends cut off. We have a bunch more for her to make too."
                .into(),
        },
    ]
}

#[test]
fn a_quote_absent_from_its_window_is_dropped() {
    let bad = RawClip {
        start: Some(crate::miner::ModelTime(Seconds::from_integer(11))),
        end: Some(crate::miner::ModelTime(Seconds::from_integer(71))),
        quote: Some("two sheets ruby crepe paper fuse them with your iron".into()),
        reason: Some("x".into()),
        moments: Vec::new(),
    };
    assert!(normalize_candidate(&bad, &lines(), &[], Seconds::from_integer(45), true).is_none());
    let good = RawClip {
        start: Some(crate::miner::ModelTime(Seconds::from_integer(700))),
        end: Some(crate::miner::ModelTime(Seconds::from_integer(720))),
        ..bad
    };
    let clip = normalize_candidate(&good, &lines(), &[], Seconds::from_integer(20), true)
        .expect("a kept clip");
    assert!(clip.start >= Seconds::from_integer(700));
    assert!(clip.end <= Seconds::from_integer(720));
    assert!(clip.quote.contains("ruby crepe"));
}

#[test]
fn a_window_inside_a_long_line_keeps_its_span() {
    let lines = [Line {
        start: Seconds::from_integer(700),
        end: Seconds::from_integer(720),
        text: "one long segment with a complete thought".into(),
    }];
    let raw = RawClip {
        start: Some(crate::miner::ModelTime(Seconds::from_integer(710))),
        end: Some(crate::miner::ModelTime(Seconds::from_integer(715))),
        ..RawClip::default()
    };
    let clip = normalize_candidate(&raw, &lines, &[], Seconds::from_integer(10), true)
        .expect("the sentence, not a four-second sliver");
    assert_eq!(clip.start, Seconds::from_integer(700));
    assert_eq!(clip.end, Seconds::from_integer(720));
}

#[test]
fn a_composite_quote_must_come_from_its_moments() {
    let lines = vec![
        Line {
            start: Seconds::from_integer(10),
            end: Seconds::from_integer(20),
            text: "alpha bravo charlie delta echo".into(),
        },
        Line {
            start: Seconds::from_integer(300),
            end: Seconds::from_integer(310),
            text: "zebra yakko xray whiskey violet".into(),
        },
        Line {
            start: Seconds::from_integer(700),
            end: Seconds::from_integer(710),
            text: "foxtrot golf hotel india juliet".into(),
        },
    ];
    let raw = RawClip {
        moments: vec![
            RawMoment {
                start: Some(crate::miner::ModelTime(Seconds::from_integer(10))),
                end: Some(crate::miner::ModelTime(Seconds::from_integer(20))),
            },
            RawMoment {
                start: Some(crate::miner::ModelTime(Seconds::from_integer(700))),
                end: Some(crate::miner::ModelTime(Seconds::from_integer(710))),
            },
        ],
        quote: Some("zebra yakko xray whiskey violet".into()),
        ..RawClip::default()
    };
    assert!(
        normalize_candidate(&raw, &lines, &[], Seconds::from_integer(10), true).is_none(),
        "words between the two moments do not validate the composite"
    );
}

#[test]
fn a_composite_is_refused_when_composites_are_disabled() {
    let raw = RawClip {
        moments: vec![
            RawMoment {
                start: Some(crate::miner::ModelTime(Seconds::from_integer(11))),
                end: Some(crate::miner::ModelTime(Seconds::from_integer(71))),
            },
            RawMoment {
                start: Some(crate::miner::ModelTime(Seconds::from_integer(700))),
                end: Some(crate::miner::ModelTime(Seconds::from_integer(710))),
            },
        ],
        ..RawClip::default()
    };
    assert!(normalize_candidate(&raw, &lines(), &[], Seconds::from_integer(10), false).is_none());
}

#[test]
fn composite_moments_are_sorted_and_deduped() {
    let raw = RawClip {
        moments: vec![
            RawMoment {
                start: Some(crate::miner::ModelTime(Seconds::from_integer(11))),
                end: Some(crate::miner::ModelTime(Seconds::from_integer(71))),
            },
            RawMoment {
                start: Some(crate::miner::ModelTime(Seconds::from_integer(700))),
                end: Some(crate::miner::ModelTime(Seconds::from_integer(710))),
            },
        ],
        quote: Some("ugly ends cut off ruby crepe paper fuse them iron".into()),
        reason: Some("two thoughts".into()),
        ..RawClip::default()
    };
    let clip = normalize_candidate(&raw, &lines(), &[], Seconds::from_integer(10), true)
        .expect("a kept composite");
    assert!(clip.is_composite());
    assert_eq!(clip.moments[0].start, Seconds::from_integer(11));
    assert_eq!(clip.moments[1].start, Seconds::from_integer(700));
    assert_eq!(clip.start, Seconds::from_integer(11));
    assert_eq!(clip.end, Seconds::from_integer(720));
}

#[test]
fn a_composite_moment_end_inside_a_long_line_stays_near_the_request() {
    let lines = vec![
        Line {
            start: Seconds::from_integer(0),
            end: Seconds::from_integer(60),
            text: "moss covering the foam".into(),
        },
        Line {
            start: Seconds::from_integer(60),
            end: Seconds::from_integer(70),
            text: "next".into(),
        },
    ];
    let raw = RawClip {
        moments: vec![
            RawMoment {
                start: Some(crate::miner::ModelTime(Seconds::from_integer(1))),
                end: Some(crate::miner::ModelTime(Seconds::from_integer(5))),
            },
            RawMoment {
                start: Some(crate::miner::ModelTime(Seconds::from_integer(10))),
                end: Some(crate::miner::ModelTime(Seconds::from_integer(12))),
            },
        ],
        quote: Some("moss".into()),
        reason: Some("two parts".into()),
        ..RawClip::default()
    };
    let clip = normalize_candidate(&raw, &lines, &[], Seconds::from_integer(4), true)
        .expect("a composite");
    assert_eq!(clip.moments[1].start, Seconds::from_integer(10));
    assert_eq!(
        clip.moments[1].end,
        Seconds::from_integer(14),
        "a 48 s line must not extend the moment; the 4 s floor does"
    );
}

#[test]
fn finalize_pads_outer_edges_drops_overlap_and_assigns_ids() {
    let constraints = Constraints {
        max_clips: 2,
        min_dur: Seconds::from_integer(4),
        max_dur: Seconds::from_integer(60),
        pad: Seconds::from_integer(1),
        composite: false,
        drop_pauses: false,
    };
    let clip = |start: i64, end: i64| SelectedClip {
        id: String::new(),
        start: Seconds::from_integer(start),
        end: Seconds::from_integer(end),
        quote: "q".into(),
        reason: "r".into(),
        moments: Vec::new(),
        score: 0.0,
        approved: false,
    };
    let kept = finalize(
        vec![clip(10, 20), clip(19, 30), clip(40, 50)],
        &constraints,
        None,
        &[],
    );
    assert_eq!(kept.len(), 2, "the overlapping clip is dropped");
    assert_eq!(kept[0].id, "clip_01");
    assert_eq!(kept[0].start, Seconds::from_integer(9), "padded head");
    assert_eq!(kept[0].end, Seconds::from_integer(21), "padded tail");
    assert_eq!(kept[1].id, "clip_02");
    assert_eq!(kept[1].score, 0.95);
    assert!(!kept[0].approved);
}

#[test]
fn finalize_padding_expands_to_the_sentence_head() {
    let constraints = Constraints {
        max_clips: 1,
        min_dur: Seconds::from_integer(1),
        max_dur: Seconds::from_integer(60),
        pad: Seconds::new(3, 2),
        ..Constraints::default()
    };
    let words = vec![
        Word {
            text: "Previous.".into(),
            start: Seconds::from_integer(2),
            end: Seconds::new(9, 2),
        },
        Word {
            text: "Target".into(),
            start: Seconds::from_integer(5),
            end: Seconds::new(26, 5),
        },
        Word {
            text: "answer.".into(),
            start: Seconds::new(26, 5),
            end: Seconds::new(11, 2),
        },
    ];
    let clip = SelectedClip {
        id: String::new(),
        start: Seconds::from_integer(5),
        end: Seconds::new(11, 2),
        quote: "q".into(),
        reason: "r".into(),
        moments: Vec::new(),
        score: 0.0,
        approved: false,
    };
    let kept = finalize(
        vec![clip],
        &constraints,
        Some(Seconds::from_integer(6)),
        &words,
    );
    assert_eq!(kept.len(), 1);
    assert_eq!(
        kept[0].start,
        Seconds::from_integer(2),
        "padded 3.5 lies inside the previous sentence, so the clip opens at 2.0"
    );
}

#[test]
fn finalize_drops_a_window_past_the_asset_and_clamps_the_rest() {
    let constraints = Constraints {
        min_dur: Seconds::from_integer(4),
        max_dur: Seconds::from_integer(60),
        pad: Seconds::from_integer(1),
        ..Constraints::default()
    };
    let clip = |start: i64, end: i64| SelectedClip {
        id: String::new(),
        start: Seconds::from_integer(start),
        end: Seconds::from_integer(end),
        quote: "q".into(),
        reason: "r".into(),
        moments: Vec::new(),
        score: 0.0,
        approved: false,
    };
    let kept = finalize(
        vec![clip(0, 20), clip(100, 110)],
        &constraints,
        Some(Seconds::from_integer(6)),
        &[],
    );
    assert_eq!(kept.len(), 1, "the window past the asset is dropped");
    assert_eq!(kept[0].end, Seconds::from_integer(6));

    let sliver = finalize(
        vec![clip(5, 110)],
        &Constraints {
            min_dur: Seconds::from_integer(45),
            max_dur: Seconds::from_integer(60),
            pad: Seconds::from_integer(0),
            ..Constraints::default()
        },
        Some(Seconds::from_integer(6)),
        &[],
    );
    assert!(
        sliver.is_empty(),
        "a clamp must not leave a sub-minimum sliver"
    );
}

#[test]
fn finalize_with_zero_max_clips_is_empty() {
    let constraints = Constraints {
        max_clips: 0,
        pad: Seconds::from_integer(0),
        ..Constraints::default()
    };
    let clip = SelectedClip {
        id: String::new(),
        start: Seconds::from_integer(10),
        end: Seconds::from_integer(20),
        quote: "q".into(),
        reason: "r".into(),
        moments: Vec::new(),
        score: 0.0,
        approved: false,
    };
    assert!(finalize(vec![clip], &constraints, None, &[]).is_empty());
}

#[test]
fn selection_round_trips_with_exact_times() {
    let selection = Selection {
        schema: SELECTION_SCHEMA.into(),
        prompt: "p".into(),
        prompt_hash: "0123456789abcdef".into(),
        asset: 7,
        asset_name: "cam_a.mp4".into(),
        asset_duration: None,
        asset_bytes: None,
        asset_modified_ms: None,
        transcript_hash: "t1-0000000000000000".into(),
        models: Models {
            miner: "fixture".into(),
            reviewer: "off".into(),
        },
        cost: None,
        tokens: None,
        review_note: None,
        review_error: None,
        constraints: Constraints::default(),
        chunks: 1,
        failed_chunks: Vec::new(),
        clips: vec![SelectedClip {
            id: "clip_01".into(),
            start: Seconds::new(3, 2),
            end: Seconds::from_integer(20),
            quote: "q".into(),
            reason: "r".into(),
            moments: Vec::new(),
            score: 1.0,
            approved: false,
        }],
    };
    let json = serde_json::to_string(&selection).expect("serialize");
    assert!(json.contains("\"3/2\""), "{json}");
    assert_eq!(
        serde_json::from_str::<Selection>(&json).expect("parse"),
        selection
    );
}

fn timed_word(text: &str, start: (i64, i64), end: (i64, i64)) -> Word {
    Word {
        text: text.into(),
        start: Seconds::new(start.0, start.1),
        end: Seconds::new(end.0, end.1),
    }
}

fn single_clip(start: i64, end: i64) -> SelectedClip {
    SelectedClip {
        id: String::new(),
        start: Seconds::from_integer(start),
        end: Seconds::from_integer(end),
        quote: "q".into(),
        reason: "r".into(),
        moments: Vec::new(),
        score: 0.0,
        approved: false,
    }
}

#[test]
fn finalize_trims_a_reaction_lead_in_after_padding() {
    let words = vec![
        timed_word("This", (10, 1), (103, 10)),
        timed_word("is", (103, 10), (106, 10)),
        timed_word("great", (106, 10), (11, 1)),
        timed_word("to", (11, 1), (112, 10)),
        timed_word("learn.", (112, 10), (12, 1)),
        timed_word("It", (121, 10), (124, 10)),
        timed_word("is.", (124, 10), (13, 1)),
        timed_word("So", (14, 1), (144, 10)),
        timed_word("we", (144, 10), (148, 10)),
        timed_word("fold.", (148, 10), (16, 1)),
    ];
    let constraints = Constraints {
        max_clips: 1,
        min_dur: Seconds::from_integer(2),
        max_dur: Seconds::from_integer(60),
        pad: Seconds::from_integer(1),
        composite: false,
        drop_pauses: false,
    };
    let kept = finalize(vec![single_clip(10, 16)], &constraints, None, &words);
    assert_eq!(kept.len(), 1);
    assert_eq!(
        kept[0].start,
        Seconds::from_integer(14),
        "padding that lands in the reaction is trimmed to the instruction"
    );
    assert_eq!(kept[0].end, Seconds::from_integer(17));
}

#[test]
fn finalize_keeps_an_instruction_opening_after_padding() {
    let words = vec![
        timed_word("Fold", (10, 1), (11, 1)),
        timed_word("the", (11, 1), (12, 1)),
        timed_word("strip.", (12, 1), (14, 1)),
    ];
    let constraints = Constraints {
        max_clips: 1,
        min_dur: Seconds::from_integer(2),
        max_dur: Seconds::from_integer(60),
        pad: Seconds::from_integer(1),
        composite: false,
        drop_pauses: false,
    };
    let kept = finalize(vec![single_clip(10, 14)], &constraints, None, &words);
    assert_eq!(kept.len(), 1);
    assert_eq!(
        kept[0].start,
        Seconds::from_integer(9),
        "the ordinary pad stays when the opening is substantive"
    );
    assert_eq!(kept[0].end, Seconds::from_integer(15));
}

#[test]
fn finalize_drop_pauses_splits_an_internal_gap_into_moments() {
    let words = vec![
        timed_word("Open", (0, 1), (2, 1)),
        timed_word("fold", (2, 1), (5, 1)),
        timed_word("Finish", (9, 1), (11, 1)),
        timed_word("glue", (11, 1), (14, 1)),
    ];
    let mut constraints = Constraints {
        max_clips: 1,
        min_dur: Seconds::from_integer(8),
        max_dur: Seconds::from_integer(60),
        pad: Seconds::from_integer(0),
        composite: true,
        drop_pauses: true,
    };
    let kept = finalize(vec![single_clip(0, 14)], &constraints, None, &words);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].moments.len(), 2, "{:?}", kept[0]);
    assert_eq!(kept[0].moments[0].start, Seconds::from_integer(0));
    assert_eq!(kept[0].moments[0].end, Seconds::from_integer(5));
    assert_eq!(kept[0].moments[1].start, Seconds::from_integer(9));
    assert_eq!(kept[0].moments[1].end, Seconds::from_integer(14));
    assert_eq!(kept[0].duration(), Seconds::from_integer(10));
    assert_eq!(kept[0].moments[0].quote, "Open fold");
    assert_eq!(kept[0].moments[1].quote, "Finish glue");

    constraints.drop_pauses = false;
    let kept = finalize(vec![single_clip(0, 14)], &constraints, None, &words);
    assert_eq!(kept.len(), 1);
    assert!(kept[0].moments.is_empty(), "pauses stay unless requested");
    assert_eq!(kept[0].duration(), Seconds::from_integer(14));
}

#[test]
fn finalize_drop_pauses_skips_a_split_leaving_a_short_piece() {
    let words = vec![
        timed_word("Open", (0, 1), (2, 1)),
        timed_word("fold", (2, 1), (5, 1)),
        timed_word("Short", (9, 1), (10, 1)),
        timed_word("tail", (10, 1), (11, 1)),
    ];
    let constraints = Constraints {
        max_clips: 1,
        min_dur: Seconds::from_integer(8),
        max_dur: Seconds::from_integer(60),
        pad: Seconds::from_integer(0),
        composite: true,
        drop_pauses: true,
    };
    let kept = finalize(vec![single_clip(0, 11)], &constraints, None, &words);
    assert_eq!(kept.len(), 1);
    assert!(kept[0].moments.is_empty(), "a 2 s tail is not a moment");
    assert_eq!(kept[0].duration(), Seconds::from_integer(11));
}

#[test]
fn drop_pauses_constraint_round_trips_only_when_enabled() {
    let on = Constraints {
        drop_pauses: true,
        ..Constraints::default()
    };
    let json = serde_json::to_string(&on).expect("serialize");
    assert!(json.contains("\"drop_pauses\":true"), "{json}");
    assert_eq!(
        serde_json::from_str::<Constraints>(&json).expect("parse"),
        on
    );
    let off = serde_json::to_string(&Constraints::default()).expect("serialize");
    assert!(!off.contains("drop_pauses"), "{off}");
}
