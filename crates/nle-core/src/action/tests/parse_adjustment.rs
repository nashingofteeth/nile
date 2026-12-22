use super::*;

#[test]
fn adjustment_add_parses_frames_seconds_and_required_length() {
    assert_eq!(
        parse("adjustment add --at 2 --frames 30", &defaults()),
        Ok(Action::AddAdjustment {
            track: 5,
            at: 2.0,
            len: crate::action::AdjustmentLen::Frames(30),
        })
    );
    assert_eq!(
        parse("adjustment add --at 2 --dur 1.5 --track 2", &defaults()),
        Ok(Action::AddAdjustment {
            track: 1,
            at: 2.0,
            len: crate::action::AdjustmentLen::Seconds(1.5),
        })
    );
    assert_eq!(
        parse("adjustment add --dur 1", &defaults()),
        Ok(Action::AddAdjustment {
            track: 5,
            at: 7.5,
            len: crate::action::AdjustmentLen::Seconds(1.0),
        })
    );
    for bad in [
        "adjustment",
        "adjustment set --at 1 --dur 2",
        "adjustment add --at 1",
        "adjustment add --at 1 --dur 1 --frames 2",
        "adjustment add --at 1 --frames 0",
        "adjustment add --at 1 --dur 0",
        "adjustment add --at 1 --dur -1",
        "adjustment add --at 1 --dur 1 --track 0",
        "adjustment add --at 1 --dur 1 --bogus 2",
    ] {
        assert!(parse(bad, &defaults()).is_err(), "{bad:?} must refuse");
    }
}

#[test]
fn range_flags_are_paired_and_exclusive() {
    assert!(parse("delete --from-seg 1", &defaults()).is_err());
    assert!(parse("delete --to-seg 2", &defaults()).is_err());
    assert!(parse("delete --from-seg 2 --to-seg 1", &defaults()).is_err());
    assert!(parse("delete --from-seg 1 --to-seg 2 --at 3", &defaults()).is_err());
    assert!(parse("yank --from-seg 1 --to-seg 2 --clip 3", &defaults()).is_err());
    assert!(parse("paste --range --ripple", &defaults()).is_err());
}
