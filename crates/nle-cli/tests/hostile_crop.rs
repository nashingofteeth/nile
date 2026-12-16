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
