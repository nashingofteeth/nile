use super::*;

#[test]
fn rgb_parse_accepts_only_unsigned_six_digit_hex() {
    assert_eq!(
        Rgb::parse("#ff0080"),
        Some(Rgb {
            r: 255,
            g: 0,
            b: 128
        })
    );
    assert_eq!(
        Rgb::parse("00FF00"),
        Some(Rgb {
            r: 0,
            g: 255,
            b: 0
        })
    );
    assert_eq!(
        Rgb::parse("  #00ff00  "),
        Some(Rgb {
            r: 0,
            g: 255,
            b: 0
        })
    );
    for bad in [
        "#+f0000",
        "+f0000",
        "#00+000",
        "00+000",
        "#-f0000",
        "-f0000",
        "#fff",
        "#gggggg",
        "ffffff00",
        "#00 ff00",
        "#",
    ] {
        assert_eq!(Rgb::parse(bad), None, "{bad:?} must be refused");
    }
}
