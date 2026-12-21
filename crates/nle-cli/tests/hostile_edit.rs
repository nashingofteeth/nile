//! The hostile edit battery: whatever the CLI is handed it must
//! - not panic (a crash is always a bug),
//! - exit 0 (accepted), 1 (refused with a message) or 2 (usage error),
//! - leave a project that still loads with a finite, non-negative length.
//!
//! The invariant cases are wording-agnostic — only whether the command held
//! the invariant matters, so a deliberate message change never touches this
//! file.

mod common;

use common::hostile::run;
use common::*;

#[test]
fn addressing_and_ranges() {
    let s = Sandbox::new();
    run(
        &s,
        &[
            ("split at 0", &[&["split", "--at", "0"]]),
            ("split at the end", &[&["split", "--at", "7"]]),
            ("split on a cut", &[&["split", "--at", "3"]]),
            ("split inside a gap", &[&["split", "--at", "3.5"]]),
            ("split at -1", &[&["split", "--at", "-1"]]),
            ("split at 999", &[&["split", "--at", "999"]]),
            (
                "split at 1e18",
                &[&["split", "--at", "1000000000000000000"]],
            ),
            (
                "split at i64::MAX hours",
                &[&["split", "--at", "9223372036854775807:00:00"]],
            ),
            ("split at abc", &[&["split", "--at", "abc"]]),
            ("split at 1:2:3:4", &[&["split", "--at", "1:2:3:4"]]),
            ("split at an empty string", &[&["split", "--at", ""]]),
            ("trim-in at 0", &[&["trim-in", "--at", "0"]]),
            ("trim-in at the end", &[&["trim-in", "--at", "7"]]),
            ("trim-out at 0", &[&["trim-out", "--at", "0"]]),
            ("delete at 7", &[&["delete", "--at", "7"]]),
            ("delete --clip 999", &[&["delete", "--clip", "999"]]),
            ("delete --seg 99", &[&["delete", "--seg", "99"]]),
            (
                "delete --seg 2^64-1",
                &[&["delete", "--seg", "18446744073709551615"]],
            ),
            ("yank --clip 999", &[&["yank", "--clip", "999"]]),
            ("paste with an empty register", &[&["paste", "--at", "1"]]),
        ],
    );
}

#[test]
fn lengths_and_rates() {
    let s = Sandbox::new();
    run(
        &s,
        &[
            ("gap frames 0", &[&["gap", "--at", "1", "--frames", "0"]]),
            ("gap frames -5", &[&["gap", "--at", "1", "--frames", "-5"]]),
            ("gap dur 0", &[&["gap", "--at", "1", "--dur", "0"]]),
            ("gap dur -2", &[&["gap", "--at", "1", "--dur", "-2"]]),
            (
                "gap frames i64::MAX",
                &[&["gap", "--at", "1", "--frames", "9223372036854775807"]],
            ),
            (
                "gap at 1e18",
                &[&["gap", "--at", "1000000000000000000", "--frames", "30"]],
            ),
            (
                "gap at 999 (bridges a void)",
                &[&["gap", "--at", "999", "--frames", "30"]],
            ),
            ("speed 0", &[&["speed", "1", "0"]]),
            ("speed -1", &[&["speed", "1", "-1"]]),
            ("speed abc", &[&["speed", "1", "abc"]]),
            ("speed 1/0", &[&["speed", "1", "1/0"]]),
            ("speed 0.000001", &[&["speed", "1", "0.000001"]]),
            ("speed 10000 (sub-frame)", &[&["speed", "2", "10000"]]),
            ("speed 1e18", &[&["speed", "1", "1000000000000000000"]]),
            (
                "speed i64::MAX/1",
                &[&["speed", "1", "9223372036854775807/1"]],
            ),
            (
                "speed 1/i64::MAX",
                &[&["speed", "1", "1/9223372036854775807"]],
            ),
            (
                "sequence add at an absurd fps, then two clips",
                &[
                    &["sequence", "add", "H", "--fps", "5000000000000000000/1"],
                    &["add", "red.mp4"],
                    &["add", "red.mp4"],
                ],
            ),
        ],
    );
}

// The rate is refused at creation (a typed `FpsTooLarge`), so the following
// adds can never reach `split_sides`/`Track::end` arithmetic that overflows.
#[test]
fn an_absurd_sequence_rate_is_refused_before_clips() {
    let s = Sandbox::new();
    s.base();
    let out = s.run(&["sequence", "add", "H", "--fps", "5000000000000000000/1"]);
    let text = merged(&out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(!text.contains("panicked"), "{text}");
    assert!(text.contains("frame rate above"), "{text}");
    for argv in [&["add", "red.mp4"][..], &["add", "red.mp4"][..]] {
        s.insist("absurd sequence rate", P, argv);
    }
    s.assert_loads("absurd sequence rate", &text);
}

#[test]
fn an_extreme_accepted_rate_survives_an_interior_edit() {
    let s = Sandbox::new();
    s.hostile_base();
    s.ok(&[
        "sequence",
        "add",
        "Extreme",
        "--width",
        "640",
        "--height",
        "360",
        "--fps",
        "9223372036854775807/86400",
    ]);
    s.ok(&["sequence", "use", "2"]);
    s.ok(&["add", "red.mp4", "--out", "1"]);
    for argv in [
        &["trim-in", "--at", "0.25"][..],
        &["split", "--at", "0.25"][..],
        &["gap", "--at", "0.25", "--frames", "1"][..],
    ] {
        let out = s.run(argv);
        let text = merged(&out);
        assert!(!text.contains("panicked"), "{argv:?}:\n{text}");
        assert!(
            matches!(out.status.code(), Some(0..=2)),
            "{argv:?} left the CLI contract:\n{text}"
        );
    }
    s.assert_loads("extreme rate interior edits", "");
}

#[test]
fn transitions() {
    let s = Sandbox::new();
    run(
        &s,
        &[
            (
                "transition frames 0",
                &[&["transition", "--at", "3", "--frames", "0"]],
            ),
            (
                "transition frames -5",
                &[&["transition", "--at", "3", "--frames", "-5"]],
            ),
            (
                "transition frames i64::MAX",
                &[&["transition", "--at", "3", "--frames", "9223372036854775807"]],
            ),
            (
                "transition dur 0",
                &[&["transition", "--at", "3", "--dur", "0"]],
            ),
            (
                "transition dur -1",
                &[&["transition", "--at", "3", "--dur", "-1"]],
            ),
            (
                "transition --frames and --dur",
                &[&["transition", "--at", "3", "--frames", "15", "--dur", "1"]],
            ),
            (
                "transition kind sideways",
                &[&["transition", "sideways", "--at", "3", "--frames", "15"]],
            ),
            (
                "transition at 0",
                &[&["transition", "--at", "0", "--frames", "15"]],
            ),
            (
                "transition at the end",
                &[&["transition", "--at", "7", "--frames", "15"]],
            ),
            (
                "transition at 1e18",
                &[&[
                    "transition",
                    "--at",
                    "1000000000000000000",
                    "--frames",
                    "15",
                ]],
            ),
            (
                "transition at 999",
                &[&["transition", "--at", "999", "--frames", "15"]],
            ),
            (
                "transition mid-clip",
                &[&["transition", "--at", "1.5", "--frames", "15"]],
            ),
            (
                "transition longer than the clip",
                &[&["transition", "--at", "3", "--dur", "99"]],
            ),
            (
                "transition at a clip|clip seam",
                &[
                    &["split", "--at", "1"],
                    &["transition", "--at", "1", "--frames", "15"],
                ],
            ),
            (
                "transition twice at one seam",
                &[
                    &["transition", "--at", "3", "--frames", "15"],
                    &["transition", "--at", "3", "--frames", "15"],
                ],
            ),
            (
                "transition then purge-stumps",
                &[
                    &["transition", "--at", "3", "--frames", "15"],
                    &["purge-stumps"],
                ],
            ),
            (
                "transition then export",
                &[
                    &["transition", "--at", "3", "--frames", "15"],
                    &["export", "-o", "tx.mp4"],
                ],
            ),
            (
                "transition then delete --seg",
                &[
                    &["transition", "--at", "3", "--frames", "15"],
                    &["delete", "--seg", "1"],
                ],
            ),
            (
                "transition then delete twice",
                &[
                    &["transition", "--at", "3", "--frames", "15"],
                    &["delete", "--at", "3.1"],
                    &["delete", "--at", "3.1"],
                ],
            ),
            (
                "transition between two gaps",
                &[
                    &["delete", "--seg", "0"],
                    &["delete", "--seg", "1"],
                    &["transition", "--at", "0", "--frames", "15"],
                ],
            ),
            (
                "transition --frames 2^63-1",
                &[&["transition", "--at", "3", "--frames", "9223372036854775807"]],
            ),
            (
                "transition --dur 1e300",
                &[&[
                    "transition",
                    "--at",
                    "3",
                    "--dur",
                    "1000000000000000000000000000000",
                ]],
            ),
            (
                "transition --frames -1",
                &[&["transition", "--at", "3", "--frames", "-1"]],
            ),
        ],
    );
}

#[test]
fn effects() {
    let s = Sandbox::new();
    run(
        &s,
        &[
            (
                "crop key without a crop",
                &[&["effect", "crop", "--clip", "1", "--at", "1"]],
            ),
            (
                "crop key outside the clip",
                &[&[
                    "effect", "crop", "--clip", "1", "--at", "9", "--x", "0", "--w", "100",
                ]],
            ),
            (
                "effect crop x 101",
                &[&["effect", "crop", "--clip", "1", "--x", "101"]],
            ),
            (
                "effect crop past the opposite edge",
                &[&["effect", "crop", "--clip", "1", "--x", "60", "--w", "60"]],
            ),
            (
                "effect scale w -1",
                &[&["effect", "scale", "--clip", "1", "--w", "-1", "--h", "10"]],
            ),
            (
                "effect scale w 2^64",
                &[&[
                    "effect",
                    "scale",
                    "--clip",
                    "1",
                    "--w",
                    "18446744073709551616",
                    "--h",
                    "10",
                ]],
            ),
            (
                "effect scale 1x1",
                &[&["effect", "scale", "--clip", "1", "--w", "1", "--h", "1"]],
            ),
            (
                "effect eq brightness abc",
                &[&["effect", "eq", "--clip", "1", "--brightness", "abc"]],
            ),
            (
                "effect eq contrast 1e18",
                &[&[
                    "effect",
                    "eq",
                    "--clip",
                    "1",
                    "--contrast",
                    "1000000000000000000",
                ]],
            ),
            (
                "effect eq brightness nan",
                &[&["effect", "eq", "--clip", "1", "--brightness", "nan"]],
            ),
            (
                "effect eq contrast inf",
                &[&["effect", "eq", "--clip", "1", "--contrast", "inf"]],
            ),
            (
                "effect eq saturation out of range",
                &[&["effect", "eq", "--clip", "1", "--saturation", "4"]],
            ),
            (
                "effect lut a missing file",
                &[&["effect", "lut", "--clip", "1", "--path", "/nope.cube"]],
            ),
            (
                "effect lut an empty path",
                &[&["effect", "lut", "--clip", "1", "--path", ""]],
            ),
            (
                "effect lut a path with commas",
                &[&["effect", "lut", "--clip", "1", "--path", "/tmp/a,b:c.cube"]],
            ),
            (
                "effect unknown kind",
                &[&["effect", "bogus", "--clip", "1"]],
            ),
            ("effect without a kind", &[&["effect", "--clip", "1"]]),
            ("effect clip 999", &[&["effect", "eq", "--clip", "999"]]),
            ("effect without --clip", &[&["effect", "eq"]]),
            (
                "effect on an audio track",
                &[
                    &["track", "add", "audio"],
                    &["effect", "eq", "--clip", "1", "--track", "2"],
                ],
            ),
            (
                "effect then purge-stumps",
                &[
                    &["effect", "eq", "--clip", "1", "--saturation", "0"],
                    &["purge-stumps"],
                ],
            ),
            (
                "effect then export a bad lut",
                &[
                    &["effect", "lut", "--clip", "1", "--path", "/nope.cube"],
                    &["export", "-o", "lx.mp4"],
                ],
            ),
            (
                "effect then speed then delete",
                &[
                    &["effect", "eq", "--clip", "1"],
                    &["speed", "1", "200"],
                    &["delete", "--clip", "1"],
                ],
            ),
        ],
    );
}

#[test]
fn speeds_next_to_transitions() {
    let s = Sandbox::new();
    run(
        &s,
        &[
            (
                "speed a transition's neighbour 1e6",
                &[
                    &["transition", "--at", "3", "--frames", "15"],
                    &["speed", "1", "1000000"],
                ],
            ),
            (
                "speed a transition's neighbour 1e-6",
                &[
                    &["transition", "--at", "3", "--frames", "15"],
                    &["speed", "1", "0.000001"],
                ],
            ),
            (
                "speed the clip out of a transition",
                &[
                    &["transition", "--at", "3", "--frames", "15"],
                    &["speed", "2", "200"],
                ],
            ),
            (
                "speed a transition id",
                &[
                    &["transition", "--at", "3", "--frames", "15"],
                    &["speed", "4", "200"],
                ],
            ),
            (
                "transition percent 0",
                &[&["transition", "--at", "3", "--percent", "0"]],
            ),
            (
                "transition percent with no blend",
                &[&["transition", "--at", "1", "--percent", "50"]],
            ),
            (
                "tiny transition percent on a blend",
                &[
                    &["transition", "--at", "3", "--frames", "15"],
                    &["transition", "--at", "3", "--percent", "0.000001"],
                ],
            ),
            (
                "transition i64::MAX frames",
                &[&["transition", "--at", "3", "--frames", "9223372036854775807"]],
            ),
        ],
    );
}

#[test]
fn extend() {
    let s = Sandbox::new();
    run(
        &s,
        &[
            (
                "extend to the same edge",
                &[&["extend", "--clip", "1", "--edge", "out", "--to", "3"]],
            ),
            (
                "extend to the opposite end",
                &[&["extend", "--clip", "1", "--edge", "out", "--to", "0"]],
            ),
            (
                "extend beyond the material",
                &[&["extend", "--clip", "1", "--edge", "out", "--to", "99"]],
            ),
            (
                "extend to -5",
                &[&["extend", "--clip", "1", "--edge", "out", "--to", "-5"]],
            ),
            (
                "extend a gap's head back",
                &[&["extend", "--seg", "1", "--edge", "in", "--to", "-2"]],
            ),
            (
                "extend --edge sideways",
                &[&["extend", "--clip", "1", "--edge", "sideways", "--to", "2"]],
            ),
            (
                "extend a missing clip",
                &[&["extend", "--clip", "999", "--edge", "in", "--to", "1"]],
            ),
        ],
    );
}

#[test]
fn tracks_and_pool() {
    let s = Sandbox::new();
    run(
        &s,
        &[
            ("track rm the only video", &[&["track", "rm", "1"]]),
            ("track rm 99", &[&["track", "rm", "99"]]),
            ("track mute 99", &[&["track", "mute", "99"]]),
            ("track add 0", &[&["add", "red.mp4", "--track", "0"]]),
            ("track add 99", &[&["add", "red.mp4", "--track", "99"]]),
            ("add --track 0", &[&["add", "red.mp4", "--track", "0"]]),
            ("media rm an in-use asset", &[&["media", "rm", "1"]]),
            ("media rm 99", &[&["media", "rm", "99"]]),
            ("undo on an empty stack", &[&["undo"]]),
            ("redo on an empty stack", &[&["redo"]]),
            ("seek -1", &[&["seek", "-1"]]),
            ("seek 1e18", &[&["seek", "1000000000000000000"]]),
        ],
    );
}

#[test]
fn a_malformed_dip_color_refuses_load_without_panicking() {
    let s = Sandbox::new();
    s.base();
    s.ok(&[
        "transition",
        "dip",
        "--color",
        "#12abff",
        "--at",
        "2",
        "--frames",
        "15",
    ]);
    let mut project: serde_json::Value =
        serde_json::from_str(&s.read(P)).expect("the base project");
    let segs = project["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array_mut()
        .expect("segments");
    let dip = segs
        .iter_mut()
        .find_map(|seg| seg.get_mut("Transition"))
        .expect("the dip segment");
    dip["kind"]["Dip"]["color"] = serde_json::json!("#12abff");
    s.write(P, &serde_json::to_string_pretty(&project).expect("json"));

    let out = s.run(&["show"]);
    let text = merged(&out);
    assert!(
        !out.status.success(),
        "a malformed color must refuse: {text}"
    );
    assert!(!text.contains("panicked"), "{text}");
    assert!(text.contains("invalid project file"), "{text}");
}

/// A full-fade span keeps the consumed clip id addressable, and lifting the
/// span retires that id: a later effect addressed to it must refuse cleanly
/// rather than panic or retarget another segment.
#[test]
fn a_full_fade_owner_id_is_stale_after_the_span_is_lifted() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["delete", "--clip", "2"]); // red, gap 2-4, blue
    s.ok(&["transition", "fade", "--at", "2", "--frames", "60"]);
    s.ok(&["effect", "eq", "--clip", "1", "--brightness", "0.2"]);
    s.ok(&["delete", "--from-seg", "0", "--to-seg", "0", "--lift"]);

    let err = s.err(&["effect", "eq", "--clip", "1", "--brightness", "0.3"]);
    assert!(err.contains("clip #1 not found"), "{err}");
    assert!(!err.contains("panicked"), "{err}");
    s.assert_loads("stale full-fade owner id", "");
}
