//! Behaviour: sequence point markers follow the timeline span an edit changes.

mod common;

use common::Sandbox;

#[test]
fn ripple_trims_shift_sequence_markers_and_undo_restores_them() {
    let s = Sandbox::new();
    s.base(); // red 0–2, green 2–4, blue 4–6
    for (title, at) in [
        ("start", "0"),
        ("head", "0.5"),
        ("seam", "1"),
        ("after", "5"),
    ] {
        s.ok(&[
            "annotation",
            "add",
            "--marker",
            title,
            "--timeline",
            "--at",
            at,
        ]);
    }

    let message = s.ok(&["trim-in", "--at", "1", "--ripple"]);
    assert!(message.contains("dropped annotation"), "{message}");
    let head = s.ok(&["annotation", "ls"]);
    assert!(!head.contains("head"), "0.5 was inside [0,1): {head}");
    assert!(head.contains("sequence 0 s"), "{head}");
    assert!(head.contains("sequence 4 s"), "{head}");
    assert!(!head.contains("sequence 5 s"), "{head}");
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let anchor_time = |title: &str| {
        let marker = project["annotations"]
            .as_array()
            .expect("annotations")
            .iter()
            .find(|a| a["kind"]["text"] == title)
            .unwrap_or_else(|| panic!("marker {title}"));
        assert_eq!(marker["anchor"]["on"], "sequence", "{marker}");
        marker["anchor"]["time"]
            .as_str()
            .expect("anchor time")
            .to_string()
    };
    assert_eq!(anchor_time("seam"), "0/1");
    assert_eq!(anchor_time("after"), "4/1");
    s.ok(&["undo"]);
    let restored = s.ok(&["annotation", "ls"]);
    for text in [
        "sequence 0 s",
        "sequence 0.5 s",
        "sequence 1 s",
        "sequence 5 s",
    ] {
        assert!(restored.contains(text), "undo restores {text}: {restored}");
    }
    assert!(restored.contains("head"), "{restored}");
}
