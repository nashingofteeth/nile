use super::tests::{case_cat, project};
use super::*;
use nle_core::Seconds;
use nle_core::timeline::{Clip, Segment};

#[test]
fn crop_notes_on_separate_shots_stay_separate() {
    let mut project = project();
    project.active_sequence_mut().timeline.tracks[0].segments = vec![
        Segment::Clip(Clip::new(
            1,
            1,
            Seconds::from_integer(0),
            Seconds::from_integer(10),
        )),
        Segment::Clip(Clip::new(
            2,
            1,
            Seconds::from_integer(20),
            Seconds::from_integer(30),
        )),
    ];
    let corrections = corrections_from_cases(
        &project,
        Some(1),
        &[
            case_cat("a", "crop", "move crop left", "timeline", 2_000.0),
            case_cat("b", "crop", "move crop right", "timeline", 12_000.0),
        ],
        1,
    );
    assert_eq!(corrections.crops.len(), 2);
    assert_eq!(
        (corrections.crops[0].start, corrections.crops[0].end),
        (Some(0.0), Some(10.0))
    );
    assert!(corrections.crops[0].shift_x < 0.0);
    assert_eq!(
        (corrections.crops[1].start, corrections.crops[1].end),
        (Some(20.0), Some(30.0))
    );
    assert!(corrections.crops[1].shift_x > 0.0);
}

#[test]
fn crop_direction_parses_contrasts_and_overcorrections() {
    let corrections = corrections_from_cases(
        &project(),
        Some(1),
        &[
            case_cat(
                "a",
                "crop",
                "move to the left, not to the right",
                "timeline",
                10_000.0,
            ),
            case_cat(
                "b",
                "crop",
                "overcorrected too far to the right",
                "timeline",
                20_000.0,
            ),
            case_cat(
                "c",
                "crop",
                "move crop over to left sooner and a little further",
                "timeline",
                30_000.0,
            ),
        ],
        1,
    );
    assert!(
        corrections.unresolved.is_empty(),
        "{:?}",
        corrections.unresolved
    );
    assert_eq!(corrections.crops.len(), 1);
    assert!((corrections.crops[0].shift_x - (-0.05 - 0.05 - 0.08)).abs() < 1e-9);
    assert_eq!(corrections.crops[0].sources, vec!["a", "b", "c"]);
}
