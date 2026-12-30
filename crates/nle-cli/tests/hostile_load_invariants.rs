//! Invariant-violating project files must refuse at load.

mod common;

use common::*;
use serde_json::json;

#[test]
fn a_positive_overflowing_playhead_refuses_load_without_panicking() {
    let s = Sandbox::new();
    s.hostile_base();
    let mut project: serde_json::Value =
        serde_json::from_str(&s.read(P)).expect("the base project");
    project["sequences"][0]["playhead"] = json!("9223372036854775807/1");
    let written = serde_json::to_string_pretty(&project).expect("json");
    s.write(P, &written);
    for argv in [&["show"][..], &["seek", "1"][..]] {
        let text = s.insist("positive overflowing playhead", P, argv);
        assert!(text.contains("playhead"), "{argv:?}: {text}");
        assert!(!text.contains("panicked"), "{argv:?}: {text}");
    }
    assert_eq!(
        s.read(P),
        written,
        "a refused playhead load does not rewrite"
    );
}

#[test]
fn duplicate_effect_kinds_refuse_load_without_panicking() {
    let s = Sandbox::new();
    s.hostile_base();
    let mut project: serde_json::Value =
        serde_json::from_str(&s.read(P)).expect("the base project");
    let clip = &mut project["sequences"][0]["timeline"]["tracks"][0]["segments"][0]["Clip"];
    let crop = json!({
        "x": 0.0,
        "y": 0.0,
        "w": 50.0,
        "h": 50.0
    });
    clip["effects"] = json!([{"Crop": crop}, {"Crop": crop}]);
    let written = serde_json::to_string_pretty(&project).expect("json");
    s.write(P, &written);
    for argv in [&["show"][..], &["seek", "1"][..]] {
        let text = s.insist("duplicate crop effects", P, argv);
        assert!(text.contains("duplicate crop effect"), "{argv:?}: {text}");
        assert!(!text.contains("panicked"), "{argv:?}: {text}");
    }
    assert_eq!(
        s.read(P),
        written,
        "a refused duplicate-effect load does not rewrite"
    );
}
