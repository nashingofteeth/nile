//! The shared `transcribe --ranges` grammar: action times plus merge.

use crate::action::{normalize_time_ranges, parse_time_ranges};
use crate::{Seconds, TimeRange};

#[test]
fn time_ranges_use_the_action_time_grammar() {
    let ranges = parse_time_ranges("0:1.5,2:3").expect("two ranges");
    assert_eq!(ranges.len(), 2);
    assert_eq!(ranges[0].start, Seconds::from_integer(0));
    assert_eq!(ranges[0].end, Seconds::new(3, 2));
    assert_eq!(ranges[1].start, Seconds::from_integer(2));
    assert_eq!(ranges[1].end, Seconds::from_integer(3));
    // `START..END` leaves `:` free for an mm:ss value on either side.
    let ranges = parse_time_ranges("1:30..2:00").expect("time-valued ends");
    assert_eq!(ranges[0].start, Seconds::from_integer(90));
    assert_eq!(ranges[0].end, Seconds::from_integer(120));

    // Overlapping and adjacent ranges collapse to one covered window, and the
    // order on the command line does not change the result.
    let merged = parse_time_ranges("0:2,1:3").expect("overlap");
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].start, Seconds::from_integer(0));
    assert_eq!(merged[0].end, Seconds::from_integer(3));
    let adjacent = parse_time_ranges("1:2,0:1").expect("adjacent");
    assert_eq!(adjacent.len(), 1);
    assert_eq!(adjacent[0].start, Seconds::from_integer(0));
    assert_eq!(adjacent[0].end, Seconds::from_integer(2));

    for bad in ["", "0", "0:", ":1", "2:1", "1:1", "-1:2", "0:1,", "0:1,bad"] {
        assert!(parse_time_ranges(bad).is_err(), "should reject {bad:?}");
    }
    let reversed = [TimeRange {
        start: Seconds::from_integer(2),
        end: Seconds::from_integer(1),
    }];
    let error = normalize_time_ranges(&reversed).expect_err("reversed");
    assert!(error.to_string().contains("2:1"), "{error}");
}
