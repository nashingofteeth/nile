//! Hostile project ids and garbage paths: duplicate entity ids, clip/transition
//! collisions, symlink loops and dangling project symlinks refuse cleanly.

mod common;

use common::*;
use serde_json::json;

/// A transition as the project JSON stores it (externally tagged).
fn transition(
    dur: &str,
    kind: &str,
    a: serde_json::Value,
    b: serde_json::Value,
) -> serde_json::Value {
    json!({ "Transition": { "id": 9, "dur": dur, "kind": kind, "a": a, "b": b } })
}

fn source(asset: u32, from: &str, to: &str) -> serde_json::Value {
    json!({ "Clip": { "asset": asset, "src_in": from, "src_out": to } })
}

/// Every id-addressed entity is validated at the CLI load boundary, not only
/// in nle-core unit tests: duplicate asset, annotation and group ids and a
/// clip/transition id collision must refuse cleanly and leave the file alone.
#[test]
fn duplicate_other_ids_refuse_load_before_any_edit() {
    fn duplicate_asset(project: &mut serde_json::Value) {
        let copy = project["media"][0].clone();
        project["media"].as_array_mut().expect("media").push(copy);
    }
    fn duplicate_annotation(project: &mut serde_json::Value) {
        let note = json!({
            "id": 1,
            "sequence": 1,
            "kind": {"kind": "note", "text": "hi"},
            "anchor": {"on": "source", "source": {"of": "asset", "id": 1}, "time": "0/1"},
            "provenance": {"actor": "Human", "at": 0}
        });
        project["annotations"] = json!([note.clone(), note]);
    }
    fn duplicate_group(project: &mut serde_json::Value) {
        let group = json!({
            "id": 1,
            "name": "CAM 1",
            "parts": [{
                "asset": 1,
                "group_start": "0/1",
                "file_start": "0/1",
                "duration": "1/1"
            }]
        });
        project["groups"] = json!([group.clone(), group]);
    }
    fn transition_collision(project: &mut serde_json::Value) {
        let segments = project["sequences"][0]["timeline"]["tracks"][0]["segments"]
            .as_array_mut()
            .expect("segments");
        let id = segments[0]["Clip"]["id"].as_u64().expect("clip id");
        let mut tr = transition("1/1", "Dissolve", source(1, "0/1", "1/1"), json!("Black"));
        tr["Transition"]["id"] = json!(id);
        segments.push(tr);
    }

    let s = Sandbox::new();
    type Case = (&'static str, fn(&mut serde_json::Value), &'static str);
    let cases: &[Case] = &[
        (
            "duplicate asset id",
            duplicate_asset,
            "asset #1 is duplicated",
        ),
        (
            "duplicate annotation id",
            duplicate_annotation,
            "annotation #1: duplicated id",
        ),
        (
            "duplicate group id",
            duplicate_group,
            "media group #1: duplicated id",
        ),
        (
            "clip/transition id collision",
            transition_collision,
            "segment #1 is duplicated",
        ),
    ];
    for &(label, mutate, expected) in cases {
        s.hostile_base();
        let mut project: serde_json::Value =
            serde_json::from_str(&s.read(P)).expect("the base project");
        mutate(&mut project);
        let written = serde_json::to_string_pretty(&project).expect("json");
        s.write(P, &written);
        for argv in [&["show"][..], &["delete", "--clip", "1"][..]] {
            let text = s.insist(label, P, argv);
            assert!(
                text.contains(expected),
                "[{label}] {argv:?} must name {expected:?}: {text}"
            );
            assert!(
                !text.contains("panicked"),
                "[{label}] {argv:?} panicked: {text}"
            );
        }
        assert_eq!(
            s.read(P),
            written,
            "[{label}] a refused load must not rewrite the project"
        );
    }
}

#[cfg(unix)]
#[test]
fn symlink_loop_and_dangling_project_paths_refuse_cleanly() {
    use std::os::unix::fs::symlink;

    let s = Sandbox::new();
    symlink("b.json", s.path().join("a.json")).expect("a -> b loop");
    symlink("a.json", s.path().join("b.json")).expect("b -> a loop");
    symlink("missing.json", s.path().join("dangling.json")).expect("dangling link");

    for path in ["a.json", "b.json", "dangling.json"] {
        for argv in [
            &["show"][..],
            &["split", "--at", "1"][..],
            &["seek", "1"][..],
        ] {
            let out = s.run_on(path, argv);
            let text = merged(&out);
            assert!(
                !text.contains("panicked"),
                "{path} {argv:?} panicked:\n{text}"
            );
            assert_eq!(
                out.status.code(),
                Some(1),
                "{path} {argv:?} must be a clean refusal:\n{text}"
            );
        }
    }
    assert!(
        !s.file("missing.json").exists(),
        "a dangling project symlink is never created"
    );
    assert!(
        !s.path().join(".nile").exists(),
        "refused garbage paths do not create state"
    );
}

#[cfg(unix)]
#[test]
fn a_symlinked_project_directory_shares_one_state_dir() {
    use std::os::unix::fs::symlink;

    let s = Sandbox::new();
    let root = s.path();
    std::fs::create_dir_all(root.join("real")).expect("real dir");
    symlink("real", root.join("link")).expect("link -> real");
    for argv in [
        &["init"][..],
        &["import", "red.mp4"][..],
        &["add", "red.mp4", "--in", "0", "--out", "2"][..],
        &["split", "--at", "1"][..],
        &["undo"][..],
    ] {
        s.ok_on("link/p.json", argv);
    }
    let real = std::fs::canonicalize(root.join("real")).expect("canonical real dir");
    let history = real.join(".nile/project-p.json/history.json");
    assert!(history.is_file(), "history lives under the real directory");
    assert!(
        !root.join(".nile").exists(),
        "the symlinked spelling creates no parallel state dir"
    );
}
