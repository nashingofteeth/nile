//! The hostile project battery: hand-edited JSON, extreme frame fields,
//! duplicate ids, exhausted id allocators and sequence shapes must hold the
//! load/edit invariants without panicking.
//!
//! Three cases are wording-sensitive exceptions to the otherwise
//! wording-agnostic battery: the two exhausted-id refusals pin
//! `no clip id left …` / `no asset id left …`, and
//! `a_duplicate_clip_id_across_tracks_refuses_load_before_any_edit` pins
//! `sequence #N: segment #M is duplicated` and deliberately leaves a project
//! that does not load. Change those messages only with their tests.

use nle_store::prelude::*;
mod common;

use common::*;
use serde_json::json;

/// The 7 s asset is coprime with 86400: at this rate the old `snap` computed
/// `7 * i64::MAX` inside `Ratio<i64>` and panicked. The reconstruction now
/// keeps the unsnapped position, so the command succeeds and the project
/// still loads with the whole 7 s. (A 5 s asset reduces and hides the bug.)
#[test]
fn detect_edits_survives_an_extreme_frame_rate() {
    let s = Sandbox::new();
    let out = s.run(&[
        "detect-edits",
        "seven.mp4",
        "--force",
        "--fps",
        "9223372036854775807/86400",
    ]);
    let text = merged(&out);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(!text.contains("panicked"), "{text}");
    s.assert_loads("detect-edits at an extreme frame rate", &text);
    let project = nle_core::Project::load(&s.file(P)).expect("the project loads");
    assert_eq!(
        project.timeline.end(),
        nle_core::Seconds::from_integer(7),
        "the full shot is reconstructed"
    );
}

#[test]
fn odd_projects() {
    let s = Sandbox::new();
    // The untouched hostile base is the "still loads" reference below.
    s.hostile_base();
    s.ok_on("empty.json", &["init", "--force"]);

    let cases: &[(&str, &str, &[&str])] = &[
        (
            "split on an empty timeline",
            "empty.json",
            &["split", "--at", "1"],
        ),
        (
            "gap on an empty timeline",
            "empty.json",
            &["gap", "--at", "1", "--frames", "30"],
        ),
        (
            "export an empty timeline",
            "empty.json",
            &["export", "-o", "x.mp4"],
        ),
        ("seek an empty timeline", "empty.json", &["seek", "5"]),
        ("track ls an empty timeline", "empty.json", &["track", "ls"]),
        (
            "media rm on an empty pool",
            "empty.json",
            &["media", "rm", "1"],
        ),
    ];
    for &(label, project, argv) in cases {
        s.insist(label, project, argv);
    }

    s.write("bad.json", "{ not json");
    s.insist("show a corrupt project", "bad.json", &["show"]);
    // Empty input reaches serde's EOF path, not the malformed-JSON path; it
    // must still exit 1 cleanly rather than panic.
    s.write("zero.json", "");
    let out = s.run_on("zero.json", &["show"]);
    let text = merged(&out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(!text.contains("panicked"), "{text}");
    s.write("old.json", r#"{"version": 3}"#);
    s.insist("show an old-version project", "old.json", &["show"]);
    s.insist("show a missing project", "nope.json", &["show"]);

    // A clip past the asset's end is not a "valid" loaded project: it must
    // refuse rather than let a later save clamp it and bump the revision.
    s.hostile_base();
    let mut past: serde_json::Value = serde_json::from_str(&s.read(P)).expect("the hostile base");
    let segments = past["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array_mut()
        .expect("segments");
    let clip = segments
        .iter_mut()
        .find_map(|segment| segment.get_mut("Clip"))
        .expect("a clip in the hostile base");
    clip["asset_out"] = json!("99/1");
    s.write(
        "past.json",
        &serde_json::to_string_pretty(&past).expect("json"),
    );
    for argv in [&["show"][..], &["seek", "1"][..]] {
        let out = s.run_on("past.json", argv);
        let text = merged(&out);
        assert_eq!(out.status.code(), Some(1), "{argv:?}: {text}");
        assert!(text.contains("outside the asset"), "{argv:?}: {text}");
        assert!(!text.contains("panicked"), "{argv:?}: {text}");
    }

    s.assert_loads("odd projects", "");
}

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

fn clip(id: u32, out: &str, speed: &str) -> serde_json::Value {
    json!({ "Clip": {
        "id": id, "asset": 1, "asset_in": "0/1", "asset_out": out,
        "speed": speed, "effects": [],
    }})
}

#[test]
fn hostile_projects() {
    let s = Sandbox::new();
    s.hostile_base();
    let base: serde_json::Value = serde_json::from_str(&s.read(P)).expect("the base project");

    // Rewrite the single video track's segments, optionally emptying the pool.
    let write = |name: &str, segments: serde_json::Value, empty_pool: bool| {
        let mut project = base.clone();
        project["sequences"][0]["timeline"]["tracks"][0]["segments"] = segments;
        if empty_pool {
            project["media"] = json!([]);
        }
        s.write(name, &serde_json::to_string_pretty(&project).expect("json"));
    };

    let black = json!("Black");
    write(
        "h_dur0.json",
        json!([transition(
            "0/1",
            "Dissolve",
            source(1, "0/1", "1/1"),
            black.clone()
        )]),
        false,
    );
    write(
        "h_span.json",
        json!([transition(
            "1/1",
            "Dissolve",
            source(1, "2/1", "1/1"),
            black.clone()
        )]),
        false,
    );
    write(
        "h_black.json",
        json!([transition("1/1", "Dissolve", black.clone(), black.clone())]),
        false,
    );
    write(
        "h_asset.json",
        json!([transition(
            "1/1",
            "Dissolve",
            source(99, "0/1", "1/1"),
            black.clone()
        )]),
        false,
    );
    write(
        "h_media.json",
        json!([transition(
            "1/1",
            "Dissolve",
            source(1, "4/1", "9/1"),
            black.clone()
        )]),
        false,
    );
    write(
        "h_kind.json",
        json!([transition("1/1", "Wipe", black.clone(), black.clone())]),
        false,
    );
    write("h_speed0.json", json!([clip(1, "3/1", "0/1")]), false);
    write(
        "h_speed_tiny.json",
        json!([clip(1, "3/1", "1/9223372036854775807")]),
        false,
    );
    write("h_speed_neg.json", json!([clip(1, "3/1", "-1/1")]), false);
    let bad_eq = json!([{ "Eq": {
        "brightness": 2.0, "contrast": 1.0, "saturation": 1.0
    }}]);
    let mut eq_clip = clip(1, "3/1", "1/1");
    eq_clip["Clip"]["effects"] = bad_eq.clone();
    write("h_effect_eq.json", json!([eq_clip]), false);
    let mut huge_origin = clip(1, "3/1", "1/1");
    huge_origin["Clip"]["effects"] = json!([{ "Crop": {
        "x": 0.0, "y": 0.0, "w": 50.0, "h": 50.0,
        "origin": "86401/1"
    }}]);
    write("h_crop_origin.json", json!([huge_origin]), false);
    let mut side = source(1, "0/1", "1/1");
    side["Clip"]["effects"] = bad_eq;
    write(
        "h_effect_transition.json",
        json!([transition("1/1", "Dissolve", side, black.clone())]),
        false,
    );
    write(
        "h_len_overflow.json",
        json!([
            clip(1, "9223372036854775807/1", "1/1"),
            clip(2, "9223372036854775807/1", "1/1")
        ]),
        false,
    );
    // Two tiny values whose exact sum overflows the rational's numerator.
    write(
        "h_len_frac.json",
        json!([
            clip(1, "1/9223372036854775807", "1/1"),
            clip(2, "1/9223372036854775806", "1/1")
        ]),
        false,
    );
    write(
        "h_empty_pool.json",
        json!([transition(
            "1/1",
            "Dissolve",
            source(1, "0/1", "1/1"),
            json!("Black")
        )]),
        true,
    );

    let cases: &[(&str, &str, &[&str])] = &[
        ("show a transition with dur 0", "h_dur0.json", &["show"]),
        (
            "show a transition with a reversed side",
            "h_span.json",
            &["show"],
        ),
        (
            "show a transition with no clip side",
            "h_black.json",
            &["show"],
        ),
        (
            "show a transition on a missing asset",
            "h_asset.json",
            &["show"],
        ),
        (
            "show a transition past its media",
            "h_media.json",
            &["show"],
        ),
        (
            "show a transition with an unknown kind",
            "h_kind.json",
            &["show"],
        ),
        ("show a clip with speed 0", "h_speed0.json", &["show"]),
        (
            "show a clip with a tiny speed",
            "h_speed_tiny.json",
            &["show"],
        ),
        (
            "show a clip with a negative speed",
            "h_speed_neg.json",
            &["show"],
        ),
        (
            "show a timeline whose length overflows",
            "h_len_overflow.json",
            &["show"],
        ),
        (
            "show a timeline of huge-denominator slivers",
            "h_len_frac.json",
            &["show"],
        ),
        (
            "show a transition with an empty pool",
            "h_empty_pool.json",
            &["show"],
        ),
        (
            "export a transition past its media",
            "h_media.json",
            &["export", "-o", "hx.mp4"],
        ),
        (
            "speed a project with a broken transition",
            "h_span.json",
            &["speed", "1", "200"],
        ),
    ];
    for &(label, project, argv) in cases {
        s.insist(label, project, argv);
    }
    for (label, project, expected) in [
        (
            "show a clip with an eq out of range",
            "h_effect_eq.json",
            "eq brightness",
        ),
        (
            "show an out-of-range effect on a transition side",
            "h_effect_transition.json",
            "eq brightness",
        ),
        (
            "show a crop origin past the timeline limit",
            "h_crop_origin.json",
            "effect parameter is out of range",
        ),
    ] {
        let text = s.insist(label, project, &["show"]);
        assert!(text.contains(expected), "[{label}] {text}");
    }
    s.assert_loads("hostile projects", "");
}

#[test]
fn hostile_sequence_shapes() {
    fn no_sequences(project: &mut serde_json::Value) {
        project["sequences"] = json!([]);
    }
    fn missing_active(project: &mut serde_json::Value) {
        project["active"] = json!(99);
    }
    fn duplicate_id(project: &mut serde_json::Value) {
        let mut copy = project["sequences"][0].clone();
        copy["id"] = json!(1);
        project["sequences"].as_array_mut().unwrap().push(copy);
    }
    fn zero_fps(project: &mut serde_json::Value) {
        project["sequences"][0]["fps"] = json!("0/1");
    }

    let s = Sandbox::new();
    type Case = (&'static str, fn(&mut serde_json::Value), &'static str);
    let cases: &[Case] = &[
        ("empty sequence list", no_sequences, "no sequences"),
        ("active id is missing", missing_active, "not found"),
        ("duplicate sequence ids", duplicate_id, "duplicated"),
        ("zero sequence fps", zero_fps, "non-positive"),
    ];
    for &(label, mutate, expected) in cases {
        s.hostile_base();
        let mut project: serde_json::Value =
            serde_json::from_str(&s.read(P)).expect("the base project");
        mutate(&mut project);
        s.write(P, &serde_json::to_string_pretty(&project).expect("json"));
        for argv in [&["show"][..], &["seek", "1"][..]] {
            let text = s.insist(label, P, argv);
            assert!(text.contains(expected), "[{label}] {argv:?}: {text}");
        }
    }
}

// `nile project migrate` deserializes a v25 body without `load`'s validate
// gate, then clamps every sequence. A bad `active` must refuse there, not
// panic in `select_sequence(...).expect`.
#[test]
fn migrate_refuses_an_invalid_active_without_panicking() {
    let s = Sandbox::new();
    type Case = (&'static str, fn(&mut serde_json::Value), &'static str);
    let cases: &[Case] = &[
        (
            "active id is missing",
            |project| project["active"] = json!(99),
            "not found",
        ),
        (
            "empty sequence list",
            |project| project["sequences"] = json!([]),
            "no sequences",
        ),
    ];
    for &(label, mutate, expected) in cases {
        s.hostile_base();
        let mut project: serde_json::Value =
            serde_json::from_str(&s.read(P)).expect("the base project");
        project["version"] = json!(25);
        mutate(&mut project);
        s.write(P, &serde_json::to_string_pretty(&project).expect("json"));
        let text = s.insist(label, P, &["project", "migrate"]);
        assert!(text.contains(expected), "[{label}] {text}");
    }
}

#[test]
fn migrate_refuses_an_invalid_current_body_before_resetting_history() {
    let s = Sandbox::new();
    s.hostile_base();
    let mut project: serde_json::Value =
        serde_json::from_str(&s.read(P)).expect("the base project");
    project["sequences"] = json!([]);
    s.write(P, &serde_json::to_string_pretty(&project).expect("json"));
    let sidecar = nle_core::edit::Histories::sidecar_path(&s.file(P));
    std::fs::create_dir_all(sidecar.parent().expect("state dir")).expect("state dir");
    let old = format!(
        "{{\"version\":{},\"stacks\":{{}}}}\n",
        nle_core::edit::HISTORY_VERSION - 1
    );
    std::fs::write(&sidecar, &old).expect("seed old history");

    let out = s.run(&["project", "migrate"]);
    let text = merged(&out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("no sequences"), "{text}");
    assert!(!text.contains("panicked"), "{text}");
    assert_eq!(
        std::fs::read_to_string(&sidecar).expect("history kept"),
        old,
        "an invalid current-version file must not reset its history sidecar"
    );
    let backups: Vec<_> = std::fs::read_dir(sidecar.parent().unwrap())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().contains(".bak"))
        .collect();
    assert!(backups.is_empty(), "no history backup was made");
}

/// The global `--project` is a path, so a raw-byte spelling must behave like
/// any other symlink to the project: commands and undo land on the real
/// `p.json`, and `state_dir`'s `canonicalize` keeps history and the register
/// under `.nile/project-p.json/` — never a lossy directory beside it. Linux-only because
/// APFS cannot store an invalid-UTF-8 name.
#[cfg(target_os = "linux")]
#[test]
fn a_non_utf8_project_path_resolves_to_the_real_state_dir() {
    use std::ffi::{OsStr, OsString};
    use std::os::unix::ffi::OsStrExt as _;

    let s = Sandbox::new();
    s.base();
    let bad = OsStr::from_bytes(b"bad-\xff.json");
    std::os::unix::fs::symlink("p.json", s.path().join(bad)).expect("a raw-byte symlink");
    let before: serde_json::Value = serde_json::from_str(&s.read(P)).expect("the base project");

    let show = s.run_os_on(bad, &[OsStr::new("show")]);
    let text = merged(&show);
    assert!(!text.contains("panicked"), "{text}");
    assert_eq!(
        show.status.code(),
        Some(0),
        "show through the raw name:\n{text}"
    );

    let split = s.run_os_on(
        bad,
        &[OsStr::new("split"), OsStr::new("--at"), OsStr::new("1")],
    );
    let text = merged(&split);
    assert!(!text.contains("panicked"), "{text}");
    assert_eq!(
        split.status.code(),
        Some(0),
        "split through the raw name:\n{text}"
    );
    let split_project: serde_json::Value =
        serde_json::from_str(&s.read(P)).expect("the split project");
    assert_ne!(
        split_project["sequences"][0]["timeline"]["tracks"],
        before["sequences"][0]["timeline"]["tracks"],
        "the split wrote the real p.json"
    );
    let history = s.state_dir().join("history.json");
    assert!(
        history.exists(),
        "history landed under the real project's state dir: {history:?}"
    );

    let undo = s.run_os_on(bad, &[OsStr::new("undo")]);
    let text = merged(&undo);
    assert!(!text.contains("panicked"), "{text}");
    assert_eq!(
        undo.status.code(),
        Some(0),
        "undo through the raw name:\n{text}"
    );
    let after: serde_json::Value = serde_json::from_str(&s.read(P)).expect("the undone project");
    assert_eq!(
        after["sequences"][0]["timeline"]["tracks"], before["sequences"][0]["timeline"]["tracks"],
        "undo restored the real p.json"
    );

    let mut state: Vec<OsString> = std::fs::read_dir(s.path().join(".nile"))
        .expect(".nile")
        .map(|entry| entry.expect("entry").file_name())
        .collect();
    state.sort();
    assert_eq!(
        state,
        vec![OsString::from("project-p.json")],
        "state lives only under the real file's key"
    );
    s.assert_loads("non-UTF-8 --project", &text);
}

/// The path-flag half: `import` takes a `PathBuf`, but `nile.json` stores
/// paths as UTF-8, so a non-UTF-8 path must be refused *before* probing — no
/// asset line, no project or history write, and no half-import of a valid
/// sibling. Linux-only because APFS cannot store an invalid-UTF-8 filename,
/// so the copy below fails with `EILSEQ` on macOS.
#[cfg(target_os = "linux")]
#[test]
fn a_non_utf8_import_path_is_refused_before_any_write() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;

    let s = Sandbox::new();
    s.base();
    let bad = OsStr::from_bytes(b"bad-\xff.mp4");

    // A real file at the non-UTF-8 name: the refusal must come from the path
    // validation, not from a missing file or the save.
    std::fs::copy(s.file("red.mp4"), s.path().join(bad)).expect("copy media to a non-UTF-8 name");
    let before = s.read(P);
    let history = s.state_dir().join("history.json");
    assert!(!history.exists(), "the fixture starts without history");

    let out = s.run_os(&[OsStr::new("import"), bad]);
    let text = merged(&out);
    assert!(
        !text.contains("panicked"),
        "a non-UTF-8 import panicked:\n{text}"
    );
    assert_eq!(
        out.status.code(),
        Some(1),
        "a non-UTF-8 import should be a clean refusal:\n{text}"
    );
    assert!(
        !text.contains('✓'),
        "no asset may be reported before the refusal:\n{text}"
    );
    assert!(
        text.contains("UTF-8"),
        "the import refusal should name UTF-8:\n{text}"
    );
    assert!(
        text.contains(bad.to_string_lossy().as_ref()),
        "the refusal should name the lossy display:\n{text}"
    );
    assert_eq!(s.read(P), before, "a refused import wrote the project");
    assert!(!history.exists(), "a refused import wrote history");
    s.assert_loads("non-UTF-8 import", &text);

    // A valid sibling (`wide169.mp4` is not in the base pool) must not be
    // imported either: the batch is refused as a whole, before probing.
    let out = s.run_os(&[OsStr::new("import"), OsStr::new("wide169.mp4"), bad]);
    let text = merged(&out);
    assert_eq!(
        out.status.code(),
        Some(1),
        "the batch with a non-UTF-8 path should be refused:\n{text}"
    );
    assert!(
        !text.contains('✓'),
        "the valid sibling must not be reported:\n{text}"
    );
    assert_eq!(
        s.read(P),
        before,
        "the valid sibling must not be half-imported:\n{text}"
    );
    assert!(!history.exists(), "a refused batch wrote history");
    let assets = s.ok(&["media", "ls"]);
    assert!(
        !assets.contains("wide169.mp4"),
        "the valid sibling entered the pool:\n{assets}"
    );
    s.assert_loads("non-UTF-8 batch", &text);
}

/// The EDL/OTIO `--media` scan pools files before building the timeline, so a
/// non-UTF-8 name there must be refused before *any* probe — otherwise it
/// half-pools and only the save complains. Linux-only for the same APFS
/// reason as the import case above.
#[cfg(target_os = "linux")]
#[test]
fn a_non_utf8_media_scan_is_refused_before_pooling() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;

    let s = Sandbox::new();
    s.base();
    let bad = OsStr::from_bytes(b"bad-\xff.mp4");
    std::fs::copy(s.file("red.mp4"), s.path().join(bad)).expect("copy media to a non-UTF-8 name");
    s.write(
        "e.edl",
        "TITLE: t\nFCM: NON-DROP FRAME\n\n\
         001  AX  V  C  00:00:00:00 00:00:01:00 01:00:00:00 01:00:01:00\n\
         * FROM CLIP NAME: red.mp4\n",
    );
    let before = s.read(P);
    let history = s.state_dir().join("history.json");
    assert!(!history.exists(), "the fixture starts without history");

    let out = s.run(&["import-edl", "e.edl", "--media", ".", "--force"]);
    let text = merged(&out);
    assert!(
        !text.contains("panicked"),
        "a non-UTF-8 media scan panicked:\n{text}"
    );
    assert_eq!(
        out.status.code(),
        Some(1),
        "a non-UTF-8 media scan should be a clean refusal:\n{text}"
    );
    assert!(
        !text.contains('✓'),
        "no asset may be reported before the refusal:\n{text}"
    );
    assert!(
        text.contains("UTF-8"),
        "the media-scan refusal should name UTF-8:\n{text}"
    );
    assert!(
        text.contains(bad.to_string_lossy().as_ref()),
        "the refusal should name the lossy display:\n{text}"
    );
    assert_eq!(s.read(P), before, "a refused media scan wrote the project");
    assert!(!history.exists(), "a refused media scan wrote history");
    s.assert_loads("non-UTF-8 --media", &text);
}

/// `add` auto-imports into the pool, so it stages an asset before the edit.
/// A non-UTF-8 path must be refused before that stage: no clip, no
/// `auto-imported` line, no project or history write. Linux-only for the same
/// APFS reason as the import case above.
#[cfg(target_os = "linux")]
#[test]
fn a_non_utf8_add_path_is_refused_before_auto_import() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;

    let s = Sandbox::new();
    s.base();
    let bad = OsStr::from_bytes(b"bad-\xff.mp4");
    std::fs::copy(s.file("red.mp4"), s.path().join(bad)).expect("copy media to a non-UTF-8 name");
    let before = s.read(P);
    let history = s.state_dir().join("history.json");
    assert!(!history.exists(), "the fixture starts without history");

    let out = s.run_os(&[OsStr::new("add"), bad]);
    let text = merged(&out);
    assert!(
        !text.contains("panicked"),
        "a non-UTF-8 add panicked:\n{text}"
    );
    assert_eq!(
        out.status.code(),
        Some(1),
        "a non-UTF-8 add should be a clean refusal:\n{text}"
    );
    assert!(
        !text.contains('✓'),
        "no clip may be reported before the refusal:\n{text}"
    );
    assert!(
        !text.contains("auto-imported"),
        "the asset must not be auto-imported:\n{text}"
    );
    assert!(
        text.contains("UTF-8"),
        "the add refusal should name UTF-8:\n{text}"
    );
    assert!(
        text.contains(bad.to_string_lossy().as_ref()),
        "the refusal should name the lossy display:\n{text}"
    );
    assert_eq!(s.read(P), before, "a refused add wrote the project");
    assert!(!history.exists(), "a refused add wrote history");
    s.assert_loads("non-UTF-8 add", &text);
}

/// Clip ids are unique across every track of a sequence, so a hand-edited
/// duplicate is refused at load: `--clip N` would otherwise be ambiguous.
#[test]
fn a_duplicate_clip_id_across_tracks_refuses_load_before_any_edit() {
    let s = Sandbox::new();
    s.hostile_base();
    let mut project: serde_json::Value =
        serde_json::from_str(&s.read(P)).expect("the base project");
    let first = project["sequences"][0]["timeline"]["tracks"][0].clone();
    let id = first["segments"][0]["Clip"]["id"]
        .as_u64()
        .expect("the first segment is a clip");
    project["sequences"][0]["timeline"]["tracks"]
        .as_array_mut()
        .expect("tracks")
        .push(first);
    let text = serde_json::to_string_pretty(&project).expect("json");
    s.write(P, &text);

    let shown = s.insist("duplicate clip id (show)", P, &["show"]);
    let id_arg = id.to_string();
    let edited = s.insist(
        "duplicate clip id (delete)",
        P,
        &["delete", "--clip", &id_arg],
    );
    for output in [&shown, &edited] {
        assert!(
            output.contains(&format!("sequence #1: segment #{id} is duplicated")),
            "the refusal must name the duplicated sequence/segment id: {output}"
        );
    }
    assert_eq!(s.read(P), text, "a refused load does not rewrite the file");
}

/// Frame fields that JSON can express but no CLI edit writes: the rational
/// parser is the first gate (a negative is not a rate it accepts), and a huge
/// but positive fps must not overflow the frame-grid arithmetic.
#[test]
fn hostile_frame_fields() {
    fn negative_playhead(project: &mut serde_json::Value) {
        project["sequences"][0]["playhead"] = json!("-3/1");
    }
    fn negative_source_span(project: &mut serde_json::Value) {
        let clip = &mut project["sequences"][0]["timeline"]["tracks"][0]["segments"][0]["Clip"];
        clip["asset_in"] = json!("-3/1");
        clip["asset_out"] = json!("-1/1");
    }
    // i64::MAX is the extreme the old `last_frame` subtraction overflowed
    // `Rational64` on. The i128 math in the `last_frame`/clamp fix keeps the
    // save path finite, so the battery can hold the real extreme.
    fn absurd_fps(project: &mut serde_json::Value) {
        project["sequences"][0]["fps"] = json!("9223372036854775807/1");
    }
    // A rate finer than `Ratio<i64>` can encode a whole second: `snap` and
    // the frame→seconds helpers must refuse, not panic.
    fn overflow_fps(project: &mut serde_json::Value) {
        project["sequences"][0]["fps"] = json!("9223372036854775807/86400");
    }

    let s = Sandbox::new();
    type Refusal = (&'static str, fn(&mut serde_json::Value), &'static str);
    let refused: &[Refusal] = &[
        (
            "negative playhead",
            negative_playhead,
            "invalid rational time",
        ),
        (
            "negative source span",
            negative_source_span,
            "invalid rational time",
        ),
    ];
    for &(label, mutate, expected) in refused {
        s.hostile_base();
        let mut project: serde_json::Value =
            serde_json::from_str(&s.read(P)).expect("the base project");
        mutate(&mut project);
        s.write(P, &serde_json::to_string_pretty(&project).expect("json"));
        for argv in [&["show"][..], &["seek", "1"][..]] {
            let text = s.insist(label, P, argv);
            assert!(text.contains(expected), "[{label}] {argv:?}: {text}");
        }
    }

    // A rate above the model ceiling is refused at load, so no edit can
    // reach unchecked frame arithmetic (the old `split_sides`/`Track::end`
    // panic class).
    s.hostile_base();
    let mut project: serde_json::Value =
        serde_json::from_str(&s.read(P)).expect("the base project");
    absurd_fps(&mut project);
    let written = serde_json::to_string_pretty(&project).expect("json");
    s.write(P, &written);
    let text = s.err(&["show"]);
    assert!(!text.contains("panicked"), "{text}");
    assert!(text.contains("frame rate above"), "{text}");
    assert_eq!(s.read(P), written, "a refused load does not rewrite");

    // A whole second at a rate whose frame is finer than `Ratio<i64>` can
    // encode: every frame→seconds crossing (`snap`, the clamp's frame grid,
    // `grid_time`) must refuse or fall back, never panic.
    s.hostile_base();
    let mut project: serde_json::Value =
        serde_json::from_str(&s.read(P)).expect("the base project");
    overflow_fps(&mut project);
    s.write(P, &serde_json::to_string_pretty(&project).expect("json"));
    for argv in [
        &["show"][..],
        &["seek", "1"][..],
        &["split", "--at", "1"][..],
        &["yank", "--seg", "0"][..],
        &["gap", "--at", "0", "--frames", "9223372036854775806"][..],
    ] {
        s.insist("overflow fps", P, argv);
    }
    s.assert_loads("overflow fps", "");

    // A tiny positive rate is the inverse extreme: `dur.den * rate.den`
    // overflows the frame-grid product, so the checked comparison must not
    // fall back to a raw multiply.
    s.hostile_base();
    let mut project: serde_json::Value =
        serde_json::from_str(&s.read(P)).expect("the base project");
    project["sequences"][0]["fps"] = json!("1/9223372036854775807");
    project["sequences"][0]["playhead"] = json!("0/1");
    s.write(P, &serde_json::to_string_pretty(&project).expect("json"));
    for argv in [
        &["speed", "1", "200"][..],
        &["gap", "--at", "1", "--frames", "1"][..],
        &["split", "--at", "1.5"][..],
    ] {
        s.insist("tiny fps edit", P, argv);
    }
    s.assert_loads("tiny fps edits", "");
}

// The last legal id is `u32::MAX - 1`; `u32::MAX` is reserved. Both the
// detect and import paths mirror the project allocator, so a hand-edited
// project at the ceiling must refuse in the ordinary 0/1/2 range, never panic
// the process (101) or wrap an id to 0.
fn set_first_clip_id(project: &mut nle_core::Project, id: u32) {
    for track in &mut project.timeline.tracks {
        for segment in &mut track.segments {
            if let nle_core::timeline::Segment::Clip(clip) = segment {
                clip.id = id;
                return;
            }
        }
    }
    panic!("the fixture has no clip");
}

#[test]
fn an_exhausted_clip_id_refuses_detect_append_without_panicking() {
    let s = Sandbox::new();
    let last = u32::MAX - 1;
    s.hostile_base();
    let path = s.file(P);
    let mut project = nle_core::Project::load(&path).expect("the hostile base loads");
    set_first_clip_id(&mut project, last);
    project
        .save(&path)
        .expect("the last legal clip id still saves");

    let out = s.run(&["detect-edits", "red.mp4", "--append"]);
    let text = merged(&out);
    let code = out.status.code().expect("an exit code");
    assert!(
        (0..=2).contains(&code),
        "an exhausted clip id must be a clean refusal, got {code}:\n{text}"
    );
    assert!(!text.contains("panicked"), "{text}");
    assert!(
        text.contains(&format!("no clip id left at #{last}")),
        "the refusal must name the exhausted clip id, not a missing probe: {text}"
    );
    s.assert_loads("detect-edits append at the last clip id", &text);
}

#[test]
fn an_exhausted_asset_pool_refuses_import_without_panicking() {
    let s = Sandbox::new();
    let last = u32::MAX - 1;
    s.ok(&["init"]);
    s.ok(&["import", "red.mp4"]);
    let path = s.file(P);
    let mut project = nle_core::Project::load(&path).expect("the pool loads");
    project.media[0].id = last;
    project
        .save(&path)
        .expect("the last legal asset id still saves");

    let out = s.run(&["import", "green.mp4", "blue.mp4"]);
    let text = merged(&out);
    let code = out.status.code().expect("an exit code");
    assert!(
        (0..=2).contains(&code),
        "an exhausted asset pool must be a clean refusal, got {code}:\n{text}"
    );
    assert!(!text.contains("panicked"), "{text}");
    assert!(
        text.contains(&format!("no asset id left at #{last}")),
        "the refusal must name the exhausted asset id, not a missing file: {text}"
    );
    s.assert_loads("import at the last asset id", &text);
}
