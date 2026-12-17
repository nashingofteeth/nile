//! `nile export-otio`: Resolve-compatible OTIO export through the CLI.

mod common;

use common::{P, Sandbox};
use serde_json::Value;

fn show_timeline(s: &Sandbox, project: &str) -> Value {
    let shown: Value =
        serde_json::from_str(&s.ok_on(project, &["show", "--json"])).expect("show JSON");
    shown["sequences"][0]["timeline"].clone()
}

#[test]
fn export_otio_writes_file_and_stdout_without_mutating_project() {
    let s = Sandbox::new();
    s.base();
    let before = std::fs::read(s.file(P)).expect("project bytes");
    let out = s.ok(&["export-otio", "out.otio"]);
    assert!(out.contains("exported out.otio"), "{out}");
    assert!(out.contains("1 track(s), 3 clip(s), 0 warning(s)"), "{out}");
    let doc: Value = serde_json::from_str(&s.read("out.otio")).expect("exported OTIO is JSON");
    assert_eq!(doc["OTIO_SCHEMA"], "Timeline.1");
    assert_eq!(doc["tracks"]["children"][0]["kind"], "Video");
    assert_eq!(
        doc["tracks"]["children"][0]["children"][0]["OTIO_SCHEMA"],
        "Clip.2"
    );
    assert_eq!(
        std::fs::read(s.file(P)).expect("project bytes after export"),
        before,
        "export does not touch nile.json"
    );

    let stdout = s.ok(&["export-otio", "-"]);
    let from_stdout: Value = serde_json::from_str(&stdout).expect("stdout OTIO JSON");
    assert_eq!(from_stdout, doc, "stdout matches the file payload");
}

#[test]
fn export_otio_selects_a_sequence_without_switching_active() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["sequence", "derive", "--from", "1", "--name", "Vertical"]);
    let out = s.ok(&["export-otio", "vertical.otio", "--sequence", "2"]);
    assert!(out.contains("exported vertical.otio"), "{out}");
    let doc: Value = serde_json::from_str(&s.read("vertical.otio")).expect("exported OTIO is JSON");
    assert_eq!(doc["name"], "Vertical");
    let listed = s.ok(&["sequence", "ls"]);
    assert!(
        listed
            .lines()
            .any(|line| line.contains("*") && line.contains("1")),
        "active sequence stays 1: {listed}"
    );
    assert!(!listed.contains("expanded"), "{listed}");
}

fn without_clip_ids(mut timeline: Value) -> Value {
    for track in timeline["tracks"].as_array_mut().unwrap() {
        for segment in track["segments"].as_array_mut().unwrap() {
            if let Some(clip) = segment.get_mut("Clip").and_then(Value::as_object_mut) {
                clip.remove("id");
            }
        }
    }
    timeline
}

#[test]
fn export_otio_round_trips_through_import_otio() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["gap", "--at", "1", "--frames", "15"]);
    let before = show_timeline(&s, P);
    s.ok(&["export-otio", "out.otio"]);
    s.ok_on("round.json", &["import-otio", "out.otio"]);
    let after = show_timeline(&s, "round.json");
    assert_eq!(
        without_clip_ids(after),
        without_clip_ids(before),
        "cuts, gaps, tracks and mute state round-trip through export-otio -> import-otio"
    );
}

#[test]
fn export_otio_warns_on_lossy_mappings_and_strict_refuses_without_writing() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["effect", "eq", "--clip", "1", "--brightness", "0.2"]);
    let project_before = std::fs::read(s.file(P)).expect("project bytes");
    s.write("keep.otio", "keep me");

    let refused = s.err(&["export-otio", "keep.otio", "--strict"]);
    assert!(
        refused.contains("lossy: track #1: clip #1 effect eq"),
        "{refused}"
    );
    assert!(refused.contains("OTIO export refused"), "{refused}");
    assert_eq!(s.read("keep.otio"), "keep me", "strict wrote nothing");
    assert_eq!(
        std::fs::read(s.file(P)).expect("project bytes"),
        project_before,
        "strict did not touch the project"
    );

    let out = s.run(&["export-otio", "keep.otio"]);
    assert!(out.status.success(), "default lossy export succeeds");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("warning: track #1: clip #1 effect eq not exported"),
        "{stderr}"
    );
    let doc: Value = serde_json::from_str(&s.read("keep.otio")).expect("lossy OTIO JSON");
    assert_eq!(doc["OTIO_SCHEMA"], "Timeline.1");
    assert!(doc["tracks"]["children"][0]["children"][0].is_object());
}
