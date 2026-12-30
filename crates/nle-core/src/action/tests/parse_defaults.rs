//! Default substitution across every defaultable verb: omitted position, track
//! and clip flags must come from [`ParseDefaults`] exactly like explicit flags.

use super::*;

#[test]
fn defaults_fill_the_same_fields_as_explicit_flags_for_every_defaultable_verb() {
    let d = defaults(); // at 7.5, track 5 (CLI track 6), clip 42
    let cases: &[(&str, &str)] = &[
        ("trim-in", "trim-in --at 7.5 --track 6"),
        ("trim-out", "trim-out --at 7.5 --track 6"),
        ("split", "split --at 7.5 --track 6"),
        ("split-all", "split-all --at 7.5"),
        ("gap", "gap --at 7.5 --track 6"),
        ("delete", "delete --at 7.5 --track 6"),
        ("yank", "yank --at 7.5 --track 6"),
        ("paste", "paste --at 7.5 --track 6"),
        ("paste --range", "paste --range --at 7.5 --track 6"),
        ("speed 50", "speed 50 --clip 42 --track 6"),
        (
            "extend --edge in --to 2",
            "extend --at 7.5 --edge in --to 2 --track 6",
        ),
        ("transition", "transition --at 7.5 --track 6"),
        ("effect eq", "effect eq --clip 42 --track 6"),
        (
            "effect rm --index 0",
            "effect rm --clip 42 --track 6 --index 0",
        ),
        ("effect clear", "effect clear --clip 42 --track 6"),
        (
            "effect crop --at 1 --x 10 --w 90",
            "effect crop --clip 42 --at 1 --x 10 --w 90 --track 6",
        ),
        (
            "delete --from-seg 1 --to-seg 2",
            "delete --from-seg 1 --to-seg 2 --track 6",
        ),
        (
            "yank --from-seg 1 --to-seg 2",
            "yank --from-seg 1 --to-seg 2 --track 6",
        ),
        (
            "annotation add hi --timeline",
            "annotation add hi --timeline --at 7.5 --track 6",
        ),
        (
            "annotation add --marker Intro --timeline",
            "annotation add --marker Intro --timeline --at 7.5 --track 6",
        ),
        (
            "annotation add --expect cam --timeline",
            "annotation add --expect cam --timeline --at 7.5 --track 6",
        ),
        (
            "text add Hello --dur 2",
            "text add Hello --at 7.5 --dur 2 --track 6",
        ),
        (
            "adjustment add --dur 2",
            "adjustment add --at 7.5 --dur 2 --track 6",
        ),
        ("text set New", "text set New --at 7.5 --track 6"),
        (
            "replace-range --to 2 --segments '[{\"Gap\":{\"duration\":\"1/1\"}}]'",
            "replace-range --at 7.5 --to 2 --segments '[{\"Gap\":{\"duration\":\"1/1\"}}]' --track 6",
        ),
        (
            "add-linked --audio-track 2 --video '{\"Clip\":{\"id\":0,\"asset\":1,\"asset_in\":\"0/1\",\"asset_out\":\"2/1\",\"speed\":\"1/1\",\"effects\":[]}}' --audio '{\"Clip\":{\"id\":0,\"asset\":1,\"asset_in\":\"0/1\",\"asset_out\":\"2/1\",\"speed\":\"1/1\",\"effects\":[]}}'",
            "add-linked --audio-track 2 --at 7.5 --track 6 --video '{\"Clip\":{\"id\":0,\"asset\":1,\"asset_in\":\"0/1\",\"asset_out\":\"2/1\",\"speed\":\"1/1\",\"effects\":[]}}' --audio '{\"Clip\":{\"id\":0,\"asset\":1,\"asset_in\":\"0/1\",\"asset_out\":\"2/1\",\"speed\":\"1/1\",\"effects\":[]}}'",
        ),
        ("unlink", "unlink --clip 42"),
        ("track mute", "track mute 6"),
    ];
    let bare = ParseDefaults::default();
    for (defaulted, explicit) in cases {
        let from_defaults =
            parse(defaulted, &d).unwrap_or_else(|e| panic!("{defaulted:?} with defaults: {e}"));
        let spelled = parse(explicit, &bare).unwrap_or_else(|e| panic!("{explicit:?}: {e}"));
        assert_eq!(
            from_defaults, spelled,
            "{defaulted:?} must source omitted flags from ParseDefaults"
        );
    }
    // With no playhead default, a target verb falls back to the default clip.
    let clip_only = ParseDefaults {
        at: None,
        track: 5,
        clip: Some(42),
    };
    assert_eq!(
        parse("delete", &clip_only).unwrap(),
        parse("delete --clip 42 --track 6", &bare).unwrap()
    );
}
