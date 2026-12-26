//! Hostile adjustment-layer inputs: old formats are refused, malformed
//! project bodies fail validation without mutating the file, and invalid
//! adjustment actions/wire payloads refuse cleanly.

mod common;

use common::*;
use serde_json::json;

fn video_track(project: &mut serde_json::Value) -> &mut Vec<serde_json::Value> {
    project["sequences"][0]["timeline"]["tracks"]
        .as_array_mut()
        .expect("tracks")
        .iter_mut()
        .find(|t| t["kind"] == "Video")
        .expect("video track")["segments"]
        .as_array_mut()
        .expect("segments")
}

#[test]
fn old_project_and_history_versions_are_refused_for_v34_v37() {
    let s = Sandbox::new();
    s.base();
    let mut v: serde_json::Value = serde_json::from_str(&s.read(P)).expect("json");
    assert_eq!(v["version"], 34);
    v["version"] = json!(33);
    s.write(P, &serde_json::to_string_pretty(&v).unwrap());
    let old = s.err(&["show"]);
    assert!(
        old.contains("project version 33 is not supported") && old.contains("v34"),
        "{old}"
    );
    assert!(old.contains("nile project migrate"), "{old}");
    // The old file is untouched by the read.
    let still: serde_json::Value = serde_json::from_str(&s.read(P)).unwrap();
    assert_eq!(still["version"], 33);

    s.base();
    let history = s.state_dir().join("history.json");
    std::fs::create_dir_all(history.parent().unwrap()).unwrap();
    std::fs::write(&history, r#"{"version":36,"stacks":{}}"#).unwrap();
    let old_hist = s.err(&["history"]);
    assert!(
        old_hist.contains("history version 36 unsupported") && old_hist.contains("v37"),
        "{old_hist}"
    );
    let out = s.err(&["split", "--at", "1"]);
    assert!(out.contains("history version 36 unsupported"), "{out}");
    // Migrate explicitly resets the old sidecar (backed up) and leaves v34
    // current.
    let migrated = s.ok(&["project", "migrate"]);
    assert!(migrated.contains("already v34"), "{migrated}");
    assert!(!history.exists());
    assert!(history.with_extension("json.v36.bak").exists());
    assert_eq!(s.ok(&["history"]), "no history for sequence #1\n");
}

#[test]
fn malformed_adjustment_project_bodies_are_refused() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["track", "add", "audio"]);
    let base = s.read(P);

    let cases: &[(&str, &str)] = &[
        ("audio track", "adjustment layer is on an audio track"),
        ("duplicate id", "segment #1 is duplicated"),
        ("zero duration", "non-positive duration"),
        ("sub-frame duration", "shorter than one frame"),
        ("out-of-range effect", "scale width/height must be 1..=1000"),
        ("unsorted keys", "effect parameter is out of range"),
    ];
    for (case, want) in cases {
        let mut project: serde_json::Value = serde_json::from_str(&base).unwrap();
        match *case {
            "audio track" => {
                let tracks = project["sequences"][0]["timeline"]["tracks"]
                    .as_array_mut()
                    .unwrap();
                let audio = tracks.iter_mut().find(|t| t["kind"] == "Audio").unwrap();
                audio["segments"].as_array_mut().unwrap().push(json!({
                    "Adjustment": {"id": 99, "duration": "1/1", "effects": []}
                }));
            }
            "duplicate id" => {
                let t = video_track(&mut project);
                t.push(json!({
                    "Adjustment": {"id": 1, "duration": "1/1", "effects": []}
                }));
            }
            "zero duration" => {
                let t = video_track(&mut project);
                t.push(json!({
                    "Adjustment": {"id": 99, "duration": "0/1", "effects": []}
                }));
            }
            "sub-frame duration" => {
                let t = video_track(&mut project);
                t.push(json!({
                    "Adjustment": {"id": 99, "duration": "1/60", "effects": []}
                }));
            }
            "out-of-range effect" => {
                let t = video_track(&mut project);
                t.push(json!({
                    "Adjustment": {
                        "id": 99,
                        "duration": "1/1",
                        "effects": [{"Scale": {"w": 0.0, "h": 100.0}}]
                    }
                }));
            }
            "unsorted keys" => {
                let t = video_track(&mut project);
                t.push(json!({
                    "Adjustment": {
                        "id": 99,
                        "duration": "1/1",
                        "effects": [{
                            "Crop": {
                                "x": 0.0, "y": 0.0, "w": 100.0, "h": 100.0,
                                "keys": [
                                    {"at": "1/1", "x": 0.0, "y": 0.0, "w": 50.0, "h": 50.0},
                                    {"at": "1/2", "x": 0.0, "y": 0.0, "w": 50.0, "h": 50.0}
                                ]
                            }
                        }]
                    }
                }));
            }
            _ => unreachable!(),
        }
        let broken = serde_json::to_string_pretty(&project).unwrap();
        s.write(P, &broken);
        let err = s.err(&["show"]);
        assert!(!err.contains("panicked"), "{case}: {err}");
        assert!(err.contains(want), "{case}: want {want:?} in:\n{err}");
        // A write command must refuse too, leaving the malformed body as it
        // was (never half-edited into a valid-looking file).
        let refused = s.err(&["gap", "--at", "1", "--frames", "1"]);
        assert!(!refused.contains("panicked"), "{case}: {refused}");
        assert_eq!(s.read(P), broken, "{case}: file changed after refusal");
    }
}

#[test]
fn invalid_adjustment_actions_and_wire_payloads_refuse_cleanly() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["track", "add", "audio"]);
    // Audio-track add through the action batch path.
    let batch = json!({
        "actions": [{"action": "add_adjustment", "track": 1, "at": 0.0,
                     "len": {"frames": 30}}]
    });
    s.write("batch.json", &serde_json::to_string_pretty(&batch).unwrap());
    let err = s.err(&["action", "apply", "--file", "batch.json"]);
    assert!(
        err.contains("adjustment layers apply to video tracks"),
        "{err}"
    );

    // Zero frames at the action boundary.
    let batch = json!({
        "actions": [{"action": "add_adjustment", "track": 0, "at": 0.0,
                     "len": {"frames": 0}}]
    });
    s.write("batch.json", &serde_json::to_string_pretty(&batch).unwrap());
    let err = s.err(&["action", "apply", "--file", "batch.json"]);
    assert!(err.contains("at least one frame"), "{err}");

    // ReplaceRange with an adjustment on an audio track is typed.
    let batch = json!({
        "actions": [{
            "action": "replace_range", "track": 1, "start": 0.0, "end": 0.0,
            "segments": [{"Adjustment": {"id": 0, "duration": "1/1", "effects": []}}]
        }]
    });
    s.write("batch.json", &serde_json::to_string_pretty(&batch).unwrap());
    let err = s.err(&["action", "apply", "--file", "batch.json"]);
    assert!(
        err.contains("adjustment layers apply to video tracks"),
        "{err}"
    );

    // The project still validates and is unchanged.
    s.ok(&["show"]);
}
