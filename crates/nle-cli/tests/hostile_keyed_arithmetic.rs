//! Hostile keyed/source arithmetic must refuse without panicking.

mod common;

use common::*;
use serde_json::json;

fn extreme_speed_project() -> Sandbox {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&["import", "red.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "1"]);
    let mut project: serde_json::Value = serde_json::from_str(&s.read(P)).expect("the project");
    let clip = &mut project["sequences"][0]["timeline"]["tracks"][0]["segments"][0]["Clip"];
    clip["asset_in"] = json!("0/1");
    clip["asset_out"] = json!("1/9223372036854775807");
    clip["speed"] = json!("1/9223372036854775807");
    s.write(P, &serde_json::to_string_pretty(&project).expect("json"));
    s
}

fn extreme_speed_edit(s: Sandbox, steps: &[&[&str]]) {
    let mut last = String::new();
    let mut code = None;
    for argv in steps {
        let out = s.run(argv);
        last = merged(&out);
        code = out.status.code();
        assert!(!last.contains("panicked"), "{argv:?}:\n{last}");
        assert!(matches!(code, Some(0..=2)), "{argv:?}:\n{last}");
        s.assert_loads("extreme speed edit", &last);
    }
    assert_eq!(code, Some(1), "the last edit should refuse:\n{last}");
    assert!(last.contains("longer than"), "{last}");
}

#[test]
fn hostile_extreme_speed_refuses_split_gap_and_paste_without_panicking() {
    for steps in [
        &[&["split", "--at", "0.5"][..]][..],
        &[&["split-all", "--at", "0.5"][..]][..],
        &[&["gap", "--at", "0.5", "--frames", "1"][..]][..],
        &[
            &["yank", "--clip", "1"][..],
            &["paste", "--at", "0.5", "--ripple"][..],
        ][..],
    ] {
        extreme_speed_edit(extreme_speed_project(), steps);
    }
}

#[test]
fn hostile_extreme_speed_refuses_baked_otio_slicing_without_panicking() {
    let s = Sandbox::new();
    s.base();
    let mut project: serde_json::Value =
        serde_json::from_str(&s.read(P)).expect("the base project");
    let clip = &mut project["sequences"][0]["timeline"]["tracks"][0]["segments"][0]["Clip"];
    clip["asset_in"] = json!("0/1");
    clip["asset_out"] = json!("1/9223372036854775807");
    clip["speed"] = json!("1/9223372036854775807");
    s.write(P, &serde_json::to_string_pretty(&project).expect("json"));
    s.ok(&["track", "add", "video"]);
    s.ok(&[
        "add",
        "green.mp4",
        "--track",
        "2",
        "--at",
        "0.5",
        "--in",
        "0",
        "--out",
        "1",
    ]);
    s.ok(&["effect", "scale", "--clip", "4", "--w", "80", "--h", "80"]);
    let out = s.run(&["export-otio", "out.otio", "--bake-effects"]);
    let text = merged(&out);
    assert!(!text.contains("panicked"), "{text}");
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("longer than"), "{text}");
    s.assert_loads("extreme speed bake", &text);
}
