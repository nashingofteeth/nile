use super::*;

#[test]
fn dip_defaults_to_white_and_accepts_named_or_hex_colors() {
    let dip = |color: Option<&str>| {
        let mut spec = "transition dip".to_string();
        if let Some(c) = color {
            spec.push_str(&format!(" --color {c}"));
        }
        match parse(&spec, &defaults()) {
            Ok(Action::Transition {
                kind: Some(TransitionKind::Dip { color }),
                ..
            }) => Ok(color),
            other => other.map(|a| panic!("unexpected action {a:?}")),
        }
    };
    assert_eq!(dip(None), Ok(crate::timeline::Rgb::WHITE));
    assert_eq!(dip(Some("white")), Ok(crate::timeline::Rgb::WHITE));
    assert_eq!(dip(Some("black")), Ok(crate::timeline::Rgb::BLACK));
    assert_eq!(
        dip(Some("#12AbFf")),
        Ok(crate::timeline::Rgb {
            r: 0x12,
            g: 0xab,
            b: 0xff
        })
    );
    // The other kinds keep their meanings and refuse a dip-only color.
    assert!(
        parse("transition dissolve --color white", &defaults())
            .unwrap_err()
            .to_string()
            .contains("--color only applies to dip")
    );
    assert!(parse("transition fade --color #ffffff", &defaults()).is_err());
    // Malformed/unknown colors refuse at parse time, not in the graph.
    for bad in ["red", "#fff", "12abff", "#gggggg", "#+f0000", "white#"] {
        let err = parse(&format!("transition dip --color {bad}"), &defaults()).unwrap_err();
        assert!(
            err.to_string()
                .contains("--color expects white, black, or #rrggbb"),
            "{bad}: {err}"
        );
    }
    assert!(
        parse("transition swirl --at 2", &defaults())
            .unwrap_err()
            .to_string()
            .contains("dissolve, fade, or dip")
    );
}
