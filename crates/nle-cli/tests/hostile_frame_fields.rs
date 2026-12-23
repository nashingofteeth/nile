//! Hostile frame fields beyond clip spans/sequence fps: text, gaps, media
//! groups and timeline/source annotation anchors must refuse cleanly.

mod common;

use common::*;
use serde_json::{Value, json};

fn track_segments(v: &mut Value) -> &mut Vec<Value> {
    v["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array_mut()
        .expect("segments")
}

#[test]
fn hostile_text_gap_group_and_anchor_frame_fields() {
    let s = Sandbox::new();
    s.hostile_base();
    s.ok(&["annotation", "add", "src", "--asset", "1", "--time", "1"]);
    s.ok(&[
        "annotation",
        "add",
        "range",
        "--timeline",
        "--at",
        "1",
        "--to",
        "2",
    ]);
    s.ok(&["text", "add", "hi", "--at", "2", "--dur", "1"]);
    let base = s.read(P);

    let check = |label: &str, mutate: &dyn Fn(&mut Value), want: &str| {
        let mut v: Value = serde_json::from_str(&base).expect("base json");
        mutate(&mut v);
        let written = serde_json::to_string_pretty(&v).expect("json");
        s.write(P, &written);
        for argv in [&["show"][..], &["seek", "1"][..]] {
            let out = s.run(argv);
            let text = merged(&out);
            assert_eq!(out.status.code(), Some(1), "{label} {argv:?}: {text}");
            assert!(!text.contains("panicked"), "{label} {argv:?}: {text}");
            if !want.is_empty() {
                assert!(text.contains(want), "{label} {argv:?}: {text}");
            }
        }
        assert_eq!(s.read(P), written, "{label}: refused load must not rewrite");
    };

    check(
        "zero text duration",
        &|v| {
            let text = track_segments(v)
                .iter_mut()
                .find_map(|seg| seg.get_mut("Text"))
                .expect("text segment");
            text["duration"] = json!("0/1");
        },
        "non-positive duration",
    );
    check(
        "overflow text duration",
        &|v| {
            let text = track_segments(v)
                .iter_mut()
                .find_map(|seg| seg.get_mut("Text"))
                .expect("text segment");
            text["duration"] = json!("9223372036854775807/1");
        },
        "",
    );
    check(
        "negative gap duration",
        &|v| {
            let gap = track_segments(v)
                .iter_mut()
                .find_map(|seg| seg.get_mut("Gap"))
                .expect("gap segment");
            gap["duration"] = json!("-1/1");
        },
        "invalid rational time",
    );
    check(
        "overflow gap duration",
        &|v| {
            let gap = track_segments(v)
                .iter_mut()
                .find_map(|seg| seg.get_mut("Gap"))
                .expect("gap segment");
            gap["duration"] = json!("9223372036854775807/1");
        },
        "",
    );
    check(
        "overflow group part",
        &|v| {
            v["groups"] = json!([{
                "id": 1,
                "name": "M",
                "parts": [{
                    "asset": 1,
                    "group_start": "0/1",
                    "file_start": "0/1",
                    "duration": "9223372036854775807/1"
                }]
            }]);
        },
        "",
    );
    check(
        "overflow timeline anchor",
        &|v| {
            let annotations = v["annotations"].as_array_mut().expect("annotations");
            let anchor = annotations
                .iter_mut()
                .find(|a| a["anchor"]["on"] == "timeline")
                .expect("timeline anchor");
            anchor["anchor"]["start"]["source"] = json!("9223372036854775807/1");
        },
        "",
    );
    check(
        "negative source anchor",
        &|v| {
            let annotations = v["annotations"].as_array_mut().expect("annotations");
            let anchor = annotations
                .iter_mut()
                .find(|a| a["anchor"]["on"] == "source")
                .expect("source anchor");
            anchor["anchor"]["time"] = json!("-1/1");
        },
        "invalid rational time",
    );
    check(
        "overflow source anchor",
        &|v| {
            let annotations = v["annotations"].as_array_mut().expect("annotations");
            let anchor = annotations
                .iter_mut()
                .find(|a| a["anchor"]["on"] == "source")
                .expect("source anchor");
            anchor["anchor"]["time"] = json!("9223372036854775807/1");
        },
        "",
    );
}
