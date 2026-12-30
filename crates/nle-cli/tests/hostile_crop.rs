//! Hostile keyed-crop inputs must not panic the exporter.

mod common;

use common::*;
use serde_json::json;

fn export_with_crop(crop: serde_json::Value) -> String {
    let s = Sandbox::new();
    s.hostile_base();
    let mut project: serde_json::Value =
        serde_json::from_str(&s.read(P)).expect("the base project");
    let clip = &mut project["sequences"][0]["timeline"]["tracks"][0]["segments"][0]["Clip"];
    clip["effects"] = json!([{"Crop": crop}]);
    s.write(P, &serde_json::to_string_pretty(&project).expect("json"));
    let out = s.run(&["export", "-o", "out.mp4"]);
    let text = merged(&out);
    assert!(!text.contains("panicked"), "{text}");
    assert_eq!(out.status.code(), Some(1), "{text}");
    s.assert_loads("hostile crop", &text);
    text
}

#[test]
fn hostile_crop_key_span_refuses_cleanly_on_export() {
    let text = export_with_crop(json!({
        "x": 0.0,
        "y": 0.0,
        "w": 100.0,
        "h": 100.0,
        "keys": [
            {"at": "1/9223372036854775807", "x": 0.0, "y": 0.0, "w": 100.0, "h": 100.0},
            {"at": "9223372036854775807/1", "x": 50.0, "y": 0.0, "w": 50.0, "h": 50.0}
        ]
    }));
    assert!(text.contains("keyed effect pass"), "{text}");
}

#[test]
fn hostile_crop_origin_refuses_cleanly_on_export() {
    let text = export_with_crop(json!({
        "x": 0.0,
        "y": 0.0,
        "w": 100.0,
        "h": 100.0,
        "origin": "1/9223372036854775807",
        "keys": [{"at": "1/1", "x": 0.0, "y": 0.0, "w": 100.0, "h": 100.0}]
    }));
    assert!(text.contains("keyed effect pass"), "{text}");
}

fn edit_with_crop(crop: serde_json::Value, steps: &[&[&str]]) -> String {
    let s = Sandbox::new();
    s.hostile_base();
    let mut project: serde_json::Value =
        serde_json::from_str(&s.read(P)).expect("the base project");
    let clip = &mut project["sequences"][0]["timeline"]["tracks"][0]["segments"][0]["Clip"];
    clip["effects"] = json!([{"Crop": crop}]);
    s.write(P, &serde_json::to_string_pretty(&project).expect("json"));
    let mut last = String::new();
    let mut code = None;
    for argv in steps {
        let out = s.run(argv);
        last = merged(&out);
        code = out.status.code();
        assert!(!last.contains("panicked"), "{argv:?}:\n{last}");
        assert!(matches!(code, Some(0..=2)), "{argv:?}:\n{last}");
        s.assert_loads("hostile keyed edit", &last);
    }
    assert_eq!(code, Some(1), "the last edit should refuse:\n{last}");
    last
}

#[test]
fn hostile_keyed_origin_refuses_split_trim_and_paste_without_panicking() {
    let crop = json!({
        "x": 0.0,
        "y": 0.0,
        "w": 100.0,
        "h": 100.0,
        "origin": "1/9223372036854775807",
        "keys": [{"at": "1/1", "x": 0.0, "y": 0.0, "w": 100.0, "h": 100.0}]
    });
    for steps in [
        &[&["split", "--at", "1.5"][..]][..],
        &[&["trim-in", "--at", "1.5"][..]][..],
        &[&["yank", "--seg", "1"][..], &["paste", "--at", "0.5"][..]][..],
    ] {
        let text = edit_with_crop(crop.clone(), steps);
        assert!(text.contains("longer than"), "{text}");
    }
}

#[test]
fn hostile_keyed_clip_refuses_extreme_speed_without_panicking() {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&["import", "red.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "1"]);
    s.ok(&["effect", "crop", "--clip", "1", "--x", "0", "--w", "50"]);
    s.ok(&[
        "effect", "crop", "--clip", "1", "--at", "0", "--x", "10", "--w", "50",
    ]);
    let mut project: serde_json::Value =
        serde_json::from_str(&s.read(P)).expect("the base project");
    let clip = &mut project["sequences"][0]["timeline"]["tracks"][0]["segments"][0]["Clip"];
    clip["speed"] = json!("5000000000000000000/1");
    s.write(P, &serde_json::to_string_pretty(&project).expect("json"));
    let out = s.run(&["speed", "1", "50"]);
    let text = merged(&out);
    assert!(!text.contains("panicked"), "{text}");
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("longer than"), "{text}");
    s.assert_loads("hostile keyed speed", &text);
}
