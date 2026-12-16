use super::tests::{case, case_cat, project};
use super::*;
use nle_core::timeline::{Clip, Gap, Segment};
use nle_core::{Seconds, Word};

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
