use super::*;
use crate::angles::AngleSpan;
use crate::pins_apply::apply;
use nle_core::timeline::{Clip, Gap};
use nle_core::{Asset, MediaGroup, MediaPart, Seconds};
use nle_expert_kit::CaseState;

fn asset(id: u32, name: &str) -> Asset {
    Asset {
        id,
        path: name.into(),
        probe: nle_core::testing::Probe::new().duration("60").build(),
    }
}

fn part(asset: u32) -> MediaPart {
    MediaPart {
        asset,
        group_start: Seconds::from_integer(0),
        file_start: Seconds::from_integer(0),
        duration: Seconds::from_integer(60),
    }
}

pub(super) fn project() -> Project {
    let mut project = Project::new();
    project.active_sequence_mut().fps = Some(Seconds::from_integer(30));
    for (id, name) in [(1, "a.mp4"), (2, "b.mp4"), (3, "c.mp4")] {
        project.media.push(asset(id, name));
    }
    for cam in 1..=3 {
        project
            .groups
            .push(MediaGroup::new(cam, format!("CAM {cam}"), vec![part(cam)]));
    }
    project
        .active_sequence_mut()
        .timeline
        .add_track(TrackKind::Video);
    project.active_sequence_mut().timeline.tracks[0]
        .segments
        .push(Segment::Clip(Clip::new(
            1,
            1,
            Seconds::from_integer(0),
            Seconds::from_integer(60),
        )));
    project
}

pub(super) fn candidate() -> Candidate {
    Candidate {
        asset: 1,
        asset_name: "a.mp4".into(),
        start: Seconds::from_integer(10),
        end: Seconds::from_integer(20),
        moments: Vec::new(),
        words: Vec::new(),
        score: 1,
        rationale: "test".into(),
        source: crate::candidate::CandidateSource::Selection,
    }
}

pub(super) fn case(id: &str, text: &str, clock: &str, time_ms: f64) -> Case {
    case_cat(id, "angle", text, clock, time_ms)
}

pub(super) fn case_cat(id: &str, category: &str, text: &str, clock: &str, time_ms: f64) -> Case {
    Case::new(id, "note", CaseState::Open).with_data(serde_json::json!({
        "source": "annotation",
        "sequence": 1,
        "category": category,
        "text": text,
        "clock": clock,
        "time_ms": time_ms,
    }))
}

pub(super) fn span(asset: u32, start: f64, end: f64) -> AngleSpan {
    AngleSpan {
        asset,
        asset_name: format!("asset{asset}"),
        start: Seconds::new((start * 1000.0) as i64, 1000),
        end: Seconds::new((end * 1000.0) as i64, 1000),
    }
}

#[test]
fn a_timeline_note_pins_a_camera_from_its_time() {
    let corrections = corrections_from_cases(
        &project(),
        Some(1),
        &[case("a", "use cam 2 here", "timeline", 12_000.0)],
        1,
    );
    assert_eq!(corrections.pins.len(), 1);
    assert_eq!(corrections.pins[0].cam, 2);
    assert_eq!(corrections.pins[0].start, 12.0);
    assert_eq!(corrections.pins[0].end, 60.0);
    assert_eq!(corrections.pins[0].sources, vec!["a"]);
}

#[test]
fn source_and_group_clocks_map_to_source_seconds() {
    let source = corrections_from_cases(
        &project(),
        Some(1),
        &[case("s", "camera#3", "source:1", 11_000.0)],
        1,
    );
    assert_eq!(source.pins[0].cam, 3);
    assert_eq!(source.pins[0].start, 11.0);

    let group = corrections_from_cases(
        &project(),
        Some(1),
        &[case("g", "back to cam 2", "group:1", 13_000.0)],
        1,
    );
    assert_eq!(group.pins[0].start, 13.0);
}

#[test]
fn avoid_and_speaker_notes_are_routed() {
    let corrections = corrections_from_cases(
        &project(),
        Some(1),
        &[
            case("a", "avoid cam 3", "timeline", 10_000.0),
            case("b", "stay on the speaker", "timeline", 12_000.0),
        ],
        1,
    );
    assert_eq!(
        corrections
            .avoid
            .iter()
            .map(|rule| rule.cam)
            .collect::<Vec<_>>(),
        vec![3]
    );
    assert_eq!(corrections.pins.len(), 1);
    assert_eq!(corrections.pins[0].cam, 1);
}

#[test]
fn ambiguous_notes_are_reported() {
    let corrections = corrections_from_cases(
        &project(),
        Some(1),
        &[case("a", "cam 2 or cam 3 here", "timeline", 12_000.0)],
        1,
    );
    assert!(corrections.pins.is_empty());
    assert_eq!(corrections.unresolved, vec!["angle"]);
}

#[test]
fn a_pin_splits_and_overrides_the_plan() {
    let spans = vec![
        span(1, 10.0, 15.0),
        span(2, 15.0, 18.0),
        span(1, 18.0, 20.0),
    ];
    let corrections = Corrections {
        sequence: None,
        pins: vec![Pin {
            start: 15.0,
            end: 60.0,
            cam: 3,
            crop_side: None,
            sequence: None,
            sources: vec!["a".into()],
        }],
        avoid: Vec::new(),
        windows: Vec::new(),
        cutoffs: Vec::new(),
        crops: Vec::new(),
        crop_anchors: Vec::new(),
        unresolved: Vec::new(),
    };
    let out = apply(&project(), &candidate(), &spans, &corrections);
    assert_eq!(
        out.iter()
            .map(|span| (span.asset, secs_f64(&span.start), secs_f64(&span.end)))
            .collect::<Vec<_>>(),
        vec![(1u32, 10.0, 15.0), (3u32, 15.0, 20.0)]
    );
}

#[test]
fn avoid_reangles_and_a_pin_wins_over_avoid() {
    let spans = vec![span(2, 10.0, 20.0)];
    let avoided = Corrections {
        sequence: None,
        pins: Vec::new(),
        avoid: vec![Avoid {
            cam: 2,
            sequence: None,
            sources: Vec::new(),
        }],
        windows: Vec::new(),
        cutoffs: Vec::new(),
        crops: Vec::new(),
        crop_anchors: Vec::new(),
        unresolved: Vec::new(),
    };
    let out = apply(&project(), &candidate(), &spans, &avoided);
    assert!(out.iter().all(|span| span.asset == 1), "{out:?}");

    let pinned = Corrections {
        sequence: None,
        pins: vec![Pin {
            start: 10.0,
            end: 20.0,
            cam: 2,
            crop_side: None,
            sequence: None,
            sources: Vec::new(),
        }],
        avoid: vec![Avoid {
            cam: 2,
            sequence: None,
            sources: Vec::new(),
        }],
        windows: Vec::new(),
        cutoffs: Vec::new(),
        crops: Vec::new(),
        crop_anchors: Vec::new(),
        unresolved: Vec::new(),
    };
    let out = apply(&project(), &candidate(), &spans, &pinned);
    assert!(out.iter().all(|span| span.asset == 2), "{out:?}");
}

#[test]
fn a_gap_before_the_clip_does_not_shift_the_pin() {
    let mut project = project();
    project.active_sequence_mut().timeline.tracks[0]
        .segments
        .insert(
            0,
            Segment::Gap(Gap {
                duration: Seconds::from_integer(5),
            }),
        );
    let corrections = corrections_from_cases(
        &project,
        Some(1),
        &[case("a", "use cam 2", "timeline", 12_000.0)],
        1,
    );
    assert_eq!(corrections.pins[0].start, 7.0);
}

#[test]
fn speaker_mentions_that_are_not_holds_stay_unresolved() {
    let corrections = corrections_from_cases(
        &project(),
        Some(1),
        &[
            case("a", "avoid the speaker", "timeline", 10_000.0),
            case("b", "the speaker is cut off", "timeline", 11_000.0),
        ],
        1,
    );
    assert!(corrections.pins.is_empty());
    assert!(corrections.avoid.is_empty());
    assert_eq!(corrections.unresolved, vec!["angle"]);
}

#[test]
fn negated_holds_do_not_pin_the_face_cam() {
    let corrections = corrections_from_cases(
        &project(),
        Some(1),
        &[
            case("a", "don't stay on the speaker", "timeline", 10_000.0),
            case(
                "b",
                "the hold on the speaker is too long",
                "timeline",
                11_000.0,
            ),
            case("c", "don't hold the speaker", "timeline", 12_000.0),
            case("d", "dont hold the host", "timeline", 13_000.0),
            case("e", "don't start with the speaker", "timeline", 14_000.0),
            case("f", "do not open on the speaker", "timeline", 15_000.0),
            case(
                "g",
                "don't begin holding on the speaker",
                "timeline",
                16_000.0,
            ),
        ],
        1,
    );
    assert!(corrections.pins.is_empty());
    assert_eq!(corrections.unresolved, vec!["angle"]);
}

#[test]
fn ambiguous_lists_and_avoid_lists_are_not_pins() {
    let ambiguous = corrections_from_cases(
        &project(),
        Some(1),
        &[case("a", "cam 2 or 3 here", "timeline", 10_000.0)],
        1,
    );
    assert!(ambiguous.pins.is_empty());

    let avoid = corrections_from_cases(
        &project(),
        Some(1),
        &[case("b", "avoid cam 2, use cam 3", "timeline", 10_000.0)],
        1,
    );
    assert_eq!(
        avoid.avoid.iter().map(|rule| rule.cam).collect::<Vec<_>>(),
        vec![2]
    );
    assert!(avoid.pins.is_empty());

    let leftmost = corrections_from_cases(
        &project(),
        Some(1),
        &[case("c", "not cam 3, avoid camera 2", "timeline", 10_000.0)],
        1,
    );
    assert_eq!(
        leftmost
            .avoid
            .iter()
            .map(|rule| rule.cam)
            .collect::<Vec<_>>(),
        vec![3]
    );
}

#[test]
fn a_pin_that_ends_mid_span_is_bounded() {
    let spans = vec![span(1, 10.0, 20.0)];
    let corrections = Corrections {
        sequence: None,
        pins: vec![Pin {
            start: 10.0,
            end: 12.0,
            cam: 2,
            crop_side: None,
            sequence: None,
            sources: Vec::new(),
        }],
        avoid: Vec::new(),
        windows: Vec::new(),
        cutoffs: Vec::new(),
        crops: Vec::new(),
        crop_anchors: Vec::new(),
        unresolved: Vec::new(),
    };
    let out = apply(&project(), &candidate(), &spans, &corrections);
    assert_eq!(
        out.iter()
            .map(|span| (span.asset, secs_f64(&span.start), secs_f64(&span.end)))
            .collect::<Vec<_>>(),
        vec![(2u32, 10.0, 12.0), (1u32, 12.0, 20.0)]
    );
}

#[test]
fn corrections_apply_on_the_deterministic_path() {
    let options = crate::candidate::SelectOptions {
        angles: true,
        corrections: Some(Corrections {
            pins: vec![Pin {
                start: 10.0,
                end: 20.0,
                cam: 2,
                crop_side: None,
                sequence: None,
                sources: Vec::new(),
            }],
            ..Corrections::default()
        }),
        ..crate::candidate::SelectOptions::default()
    };
    let spans = crate::plan::planned_angles(&project(), &candidate(), &options).expect("plan");
    assert!(!spans.is_empty());
    assert!(spans.iter().all(|span| span.asset == 2), "{spans:?}");
    assert_eq!(spans.first().expect("first").start, candidate().start);
    assert_eq!(spans.last().expect("last").end, candidate().end);
}

#[test]
fn pins_land_on_the_exact_frame_grid() {
    let spans = vec![span(1, 10.0, 20.0)];
    let corrections = Corrections {
        sequence: None,
        pins: vec![Pin {
            start: 12.34,
            end: 20.0,
            cam: 2,
            crop_side: None,
            sequence: None,
            sources: Vec::new(),
        }],
        ..Corrections::default()
    };
    let out = apply(&project(), &candidate(), &spans, &corrections);
    let fps = project().fps;
    let expected = nle_core::grid_time(fps.as_ref(), 12.34);
    assert_eq!(out.len(), 2);
    assert_eq!(out[1].start, expected);
}

#[test]
fn writes_regenerate_one_sequence_and_keep_another() {
    let mut file = Corrections {
        sequence: Some(1),
        pins: vec![Pin {
            start: 10.0,
            end: 20.0,
            cam: 1,
            crop_side: None,
            sequence: Some(1),
            sources: vec!["a".into()],
        }],
        avoid: vec![Avoid {
            cam: 3,
            sequence: Some(1),
            sources: vec!["a".into()],
        }],
        ..Corrections::default()
    };
    // Rewriting sequence 1 retracts its old pin/avoid (the note changed) and
    // keeps sequence 2 untouched.
    file.pins.push(Pin {
        start: 30.0,
        end: 40.0,
        cam: 1,
        crop_side: None,
        sequence: Some(2),
        sources: vec!["z".into()],
    });
    merge_corrections(
        &mut file,
        Corrections {
            sequence: Some(1),
            pins: vec![Pin {
                start: 20.0,
                end: 30.0,
                cam: 2,
                crop_side: None,
                sequence: Some(1),
                sources: vec!["c".into()],
            }],
            avoid: Vec::new(),
            windows: Vec::new(),
            cutoffs: Vec::new(),
            crops: Vec::new(),
            crop_anchors: Vec::new(),
            unresolved: vec!["crop".into()],
        },
    );
    assert_eq!(file.pins.len(), 2);
    assert_eq!(file.pins[0].cam, 2);
    assert_eq!(file.avoid.len(), 0);
    assert_eq!(file.unresolved, vec!["crop"]);
}

#[test]
fn two_notes_at_one_moment_union_their_sources() {
    let corrections = corrections_from_cases(
        &project(),
        Some(1),
        &[
            case("a", "use cam 2", "timeline", 10_000.0),
            case("b", "cut to cam 2", "timeline", 10_000.0),
            case("c", "avoid cam 3", "timeline", 10_000.0),
            case("d", "not camera 3", "timeline", 10_000.0),
        ],
        1,
    );
    assert_eq!(corrections.pins.len(), 1);
    assert_eq!(corrections.pins[0].sources, vec!["a", "b"]);
    assert_eq!(corrections.avoid.len(), 1);
    assert_eq!(corrections.avoid[0].sources, vec!["c", "d"]);
}

#[test]
fn pins_from_another_sequence_are_ignored() {
    let corrections = Corrections {
        sequence: Some(2),
        pins: vec![Pin {
            start: 10.0,
            end: 20.0,
            cam: 2,
            crop_side: None,
            sequence: Some(2),
            sources: Vec::new(),
        }],
        avoid: vec![Avoid {
            cam: 1,
            sequence: Some(2),
            sources: Vec::new(),
        }],
        windows: Vec::new(),
        cutoffs: Vec::new(),
        crops: Vec::new(),
        crop_anchors: Vec::new(),
        unresolved: Vec::new(),
    };
    let spans = vec![span(1, 10.0, 20.0)];
    let out = apply(&project(), &candidate(), &spans, &corrections);
    assert_eq!(
        out.iter()
            .map(|span| (span.asset, secs_f64(&span.start), secs_f64(&span.end)))
            .collect::<Vec<_>>(),
        vec![(1u32, 10.0, 20.0)]
    );
}

#[test]
fn a_foreign_pin_does_not_bridge_a_gap() {
    let spans = vec![span(1, 10.0, 12.0), span(1, 14.0, 20.0)];
    let corrections = Corrections {
        sequence: Some(2),
        pins: vec![Pin {
            start: 13.0,
            end: 13.5,
            cam: 2,
            crop_side: None,
            sequence: Some(2),
            sources: Vec::new(),
        }],
        ..Corrections::default()
    };
    let out = apply(&project(), &candidate(), &spans, &corrections);
    assert_eq!(
        out.iter()
            .map(|span| (span.asset, secs_f64(&span.start), secs_f64(&span.end)))
            .collect::<Vec<_>>(),
        vec![(1u32, 10.0, 12.0), (1u32, 14.0, 20.0)]
    );
}

#[test]
fn crop_notes_produce_a_scale_and_shift() {
    let corrections = corrections_from_cases(
        &project(),
        Some(1),
        &[
            case_cat("a", "crop", "crop tighter", "timeline", 10_000.0),
            case_cat("b", "crop", "nudge right", "timeline", 11_000.0),
        ],
        1,
    );
    assert_eq!(corrections.crops.len(), 1);
    assert!((corrections.crops[0].scale - 0.9).abs() < 1e-9);
    assert!((corrections.crops[0].shift_x - 0.05).abs() < 1e-9);
    assert_eq!(corrections.crops[0].sources, vec!["a", "b"]);
    assert_eq!(corrections.crop_for(Some(1)), Some((0.9, 0.05)));
    assert_eq!(corrections.crop_for(Some(2)), None, "other sequence");
}

#[test]
fn writes_keep_another_sequences_cutoffs_and_crops() {
    let mut file = Corrections {
        sequence: Some(1),
        cutoffs: vec![Cutoff {
            at: 10.0,
            asset: None,
            sequence: Some(1),
            sources: vec!["a".into()],
        }],
        crops: vec![CropAdjust {
            scale: 0.9,
            shift_x: 0.0,
            sequence: Some(1),
            sources: vec!["a".into()],
        }],
        crop_anchors: vec![CropAnchor {
            at: 10.0,
            asset: None,
            sequence: Some(1),
            sources: vec!["a".into()],
        }],
        ..Corrections::default()
    };
    merge_corrections(
        &mut file,
        Corrections {
            sequence: Some(2),
            cutoffs: vec![Cutoff {
                at: 20.0,
                asset: None,
                sequence: Some(2),
                sources: vec!["b".into()],
            }],
            crops: vec![CropAdjust {
                scale: 1.1,
                shift_x: 0.0,
                sequence: Some(2),
                sources: vec!["b".into()],
            }],
            crop_anchors: vec![CropAnchor {
                at: 20.0,
                asset: None,
                sequence: Some(2),
                sources: vec!["b".into()],
            }],
            ..Corrections::default()
        },
    );
    assert_eq!(file.cutoffs.len(), 2);
    assert_eq!(file.crops.len(), 2);
    assert_eq!(
        file.crop_anchors.len(),
        2,
        "both sequences' anchors survive"
    );
}

#[test]
fn negated_and_ambiguous_crop_notes_are_unresolved() {
    let corrections = corrections_from_cases(
        &project(),
        Some(1),
        &[
            case_cat("a", "crop", "don't crop tighter", "timeline", 10_000.0),
            case_cat("b", "crop", "crop the brighter side", "timeline", 11_000.0),
            case_cat(
                "c",
                "crop",
                "don't make the crop tighter",
                "timeline",
                12_000.0,
            ),
            case_cat("d", "crop", "not the left side", "timeline", 13_000.0),
            case_cat(
                "e",
                "crop",
                "don't crop the subject here",
                "timeline",
                14_000.0,
            ),
            case_cat("f", "crop", "this is too tight", "timeline", 15_000.0),
        ],
        1,
    );
    assert!(corrections.crops.is_empty());
    assert!(corrections.crop_anchors.is_empty());
    assert_eq!(corrections.unresolved, vec!["crop"]);
}

#[test]
fn an_unresolvable_anchor_note_is_unresolved() {
    let corrections = corrections_from_cases(
        &project(),
        Some(1),
        &[case_cat(
            "a",
            "crop",
            "crop the subject here",
            "timeline",
            70_000.0,
        )],
        1,
    );
    assert!(corrections.crop_anchors.is_empty());
    assert_eq!(corrections.unresolved, vec!["crop"]);
}

#[test]
fn crop_anchors_filter_by_asset_and_sequence() {
    let corrections = Corrections {
        crop_anchors: vec![CropAnchor {
            at: 12.0,
            asset: Some(2),
            sequence: Some(2),
            sources: Vec::new(),
        }],
        ..Corrections::default()
    };
    assert_eq!(corrections.crop_anchors_for(Some(2), 2), vec![12.0]);
    assert!(corrections.crop_anchors_for(Some(1), 2).is_empty());
    assert!(corrections.crop_anchors_for(Some(2), 1).is_empty());
}

#[test]
fn cutoffs_at_one_time_on_two_assets_both_survive() {
    let corrections = corrections_from_cases(
        &project(),
        Some(1),
        &[
            case_cat("a", "timing", "cut off", "source:2", 19_000.0),
            case_cat("b", "timing", "cut off", "source:3", 19_000.0),
            case_cat("c", "timing", "cut off", "source:2", 19_000.0),
        ],
        1,
    );
    assert_eq!(corrections.cutoffs.len(), 2);
    assert_eq!(
        corrections
            .cutoffs
            .iter()
            .map(|cutoff| cutoff.asset)
            .collect::<Vec<_>>(),
        vec![Some(2), Some(3)]
    );
}

#[test]
fn a_crop_note_can_anchor_the_subject_at_its_time() {
    let corrections = corrections_from_cases(
        &project(),
        Some(1),
        &[case_cat(
            "a",
            "crop",
            "crop the subject here",
            "timeline",
            12_000.0,
        )],
        1,
    );
    assert_eq!(corrections.crop_anchors.len(), 1);
    assert_eq!(corrections.crop_anchors[0].at, 12.0);
    assert_eq!(corrections.crop_anchors_for(Some(1), 1), vec![12.0]);
    assert!(corrections.crop_anchors_for(Some(2), 1).is_empty());
}

#[test]
fn writing_a_sequence_retracts_its_old_anchor() {
    let mut file = Corrections {
        crop_anchors: vec![CropAnchor {
            at: 10.0,
            asset: None,
            sequence: Some(1),
            sources: Vec::new(),
        }],
        ..Corrections::default()
    };
    merge_corrections(
        &mut file,
        Corrections {
            sequence: Some(1),
            crop_anchors: vec![CropAnchor {
                at: 30.0,
                asset: None,
                sequence: Some(1),
                sources: Vec::new(),
            }],
            ..Corrections::default()
        },
    );
    assert_eq!(file.crop_anchors.len(), 1);
    assert_eq!(file.crop_anchors[0].at, 30.0);
}

#[test]
fn a_gap_note_maps_to_source_through_the_next_clip_and_keeps_its_crop_side() {
    let mut project = project();
    project.active_sequence_mut().timeline.tracks[0].segments = vec![
        Segment::Clip(Clip::new(
            1,
            1,
            Seconds::from_integer(0),
            Seconds::from_integer(10),
        )),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(4),
        }),
        Segment::Clip(Clip::new(
            2,
            2,
            Seconds::from_integer(20),
            Seconds::from_integer(26),
        )),
    ];
    let corrections = corrections_from_cases(
        &project,
        Some(1),
        &[case(
            "a",
            "put cam 1 shot in this cap cropped to left side person",
            "timeline",
            10_000.0,
        )],
        1,
    );
    assert_eq!(corrections.unresolved, Vec::<String>::new());
    assert_eq!(corrections.pins.len(), 1);
    assert_eq!(corrections.pins[0].cam, 1);
    assert_eq!(corrections.pins[0].start, 16.0);
    assert_eq!(corrections.pins[0].end, 20.0);
    assert_eq!(
        corrections.pins[0].crop_side,
        Some(crate::speakers::Side::Left)
    );
}

#[test]
fn a_brief_cutaway_returns_to_the_named_camera() {
    let corrections = corrections_from_cases(
        &project(),
        Some(1),
        &[case(
            "a",
            "briefly cut to cam 1 here (to speaker) then back to cam 2 for putting wire in ball",
            "timeline",
            12_000.0,
        )],
        1,
    );
    assert_eq!(corrections.unresolved, Vec::<String>::new());
    assert_eq!(corrections.pins.len(), 2);
    assert_eq!(corrections.pins[0].cam, 1);
    assert_eq!(corrections.pins[0].start, 12.0);
    assert_eq!(corrections.pins[0].end, 14.0);
    assert_eq!(corrections.pins[1].cam, 2);
    assert_eq!(corrections.pins[1].start, 14.0);
    assert_eq!(corrections.pins[1].end, 60.0);
}

#[test]
fn more_before_extends_the_window_to_the_previous_sentence_head() {
    let words = vec![
        Word {
            text: "Earlier.".into(),
            start: Seconds::from_integer(4),
            end: Seconds::from_integer(5),
        },
        Word {
            text: "Middle".into(),
            start: Seconds::from_integer(5),
            end: Seconds::from_integer(9),
        },
        Word {
            text: "sentence.".into(),
            start: Seconds::from_integer(9),
            end: Seconds::from_integer(12),
        },
    ];
    let corrections = corrections_from_cases_with_words(
        &project(),
        Some(1),
        &[case_cat(
            "a",
            "other",
            "was there more before this? feels like we're coming in the middle of a sentence",
            "timeline",
            10_000.0,
        )],
        1,
        &words,
    );
    assert_eq!(corrections.windows.len(), 1);
    assert_eq!(corrections.windows[0].start, Some(5.0));
    assert_eq!(corrections.windows[0].end, None);
}

#[test]
fn empty_corrections_leave_the_plan_alone() {
    let spans = vec![span(1, 10.0, 20.0)];
    let out = apply(&project(), &candidate(), &spans, &Corrections::default());
    assert_eq!(out, spans);
}

#[test]
fn selecting_cases_keeps_other_cases_entries() {
    use crate::pins_remove::merge_selected_corrections;
    use std::collections::BTreeSet;
    let mut file = Corrections::default();
    file.pins.push(Pin {
        start: 0.0,
        end: 1.0,
        cam: 2,
        crop_side: None,
        sequence: Some(1),
        sources: vec!["a".into()],
    });
    file.avoid.push(Avoid {
        cam: 2,
        sequence: Some(1),
        sources: vec!["b".into()],
    });
    let fresh = Corrections {
        sequence: Some(1),
        pins: vec![Pin {
            start: 2.0,
            end: 3.0,
            cam: 3,
            crop_side: None,
            sequence: Some(1),
            sources: vec!["a".into()],
        }],
        ..Corrections::default()
    };
    merge_selected_corrections(&mut file, fresh, &BTreeSet::from(["a".to_string()]));
    assert_eq!(file.pins.len(), 1);
    assert_eq!(file.pins[0].cam, 3, "the selected case was re-distilled");
    assert_eq!(file.avoid.len(), 1, "the unselected case survives");
    assert_eq!(file.avoid[0].sources, vec!["b".to_string()]);

    // A selected case that now yields nothing retracts only its own entry.
    let fresh = Corrections {
        sequence: Some(1),
        ..Corrections::default()
    };
    merge_selected_corrections(&mut file, fresh, &BTreeSet::from(["a".to_string()]));
    assert!(file.pins.is_empty());
    assert_eq!(file.avoid.len(), 1);
}
