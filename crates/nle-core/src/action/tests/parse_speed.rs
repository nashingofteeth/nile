use super::*;

#[test]
fn decimal_speed_percentages_are_exact_rationals() {
    assert_eq!(
        parse_speed_percent("0.7").unwrap(),
        Seconds::new(7, 1000),
        "a decimal percentage must not cross f64"
    );
    assert_eq!(
        parse_speed_percent("33.33").unwrap(),
        Seconds::new(3333, 10000)
    );
    assert_eq!(
        parse_speed_percent("100").unwrap(),
        Seconds::from_integer(1)
    );
    assert_eq!(parse_speed_percent("50").unwrap(), Seconds::new(1, 2));
    assert_eq!(parse_speed_percent("1").unwrap(), Seconds::new(1, 100));
    for bad in ["3/2", "-1", "0", "abc", "5.", ".", ""] {
        assert!(parse_speed_percent(bad).is_err(), "{bad:?} must be refused");
    }
}
