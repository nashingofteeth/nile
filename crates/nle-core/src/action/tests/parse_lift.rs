//! The range Lift spelling: `--lift` is the one new flag; `--ripple` stays
//! redundant for a range and a single delete has no lift.

use super::*;

#[test]
fn a_range_lifts_only_through_the_new_spelling() {
    // A range still ripples by default, so `--ripple` is redundant and
    // `--lift` is the one new spelling; a single delete has no lift.
    assert_eq!(
        parse("delete --from-seg 1 --to-seg 2", &defaults()),
        Ok(Action::DeleteRange {
            track: 5,
            start: 1,
            end: 2,
            ripple: true,
        })
    );
    assert_eq!(
        parse("delete --from-seg 1 --to-seg 2 --lift", &defaults()),
        Ok(Action::DeleteRange {
            track: 5,
            start: 1,
            end: 2,
            ripple: false,
        })
    );
    assert!(parse("delete --from-seg 1 --to-seg 2 --ripple", &defaults()).is_err());
    assert!(parse("delete --clip 1 --lift", &defaults()).is_err());
}
