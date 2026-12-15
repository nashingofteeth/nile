//! Behaviour: sequence commands, their sizes and their undo.
//!

mod common;

use common::*;
use serde_json::json;

#[test]
fn two_sequences_export_at_their_own_sizes() {
    let s = Sandbox::new();
    s.base(); // sequence 1: 320x240, three clips

    s.ok(&[
        "sequence", "add", "Vertical", "--width", "1080", "--height", "1920", "--fps", "30/1",
    ]);
    let list = s.ok(&["sequence", "ls"]);
    assert!(list.contains("* #1"), "{list}");
    assert!(list.contains("#2  Vertical"), "{list}");
    assert!(list.contains("1080×1920"), "{list}");

    s.ok(&["sequence", "use", "2"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "2"]);
    s.ok(&["export", "-o", "vertical.mp4"]);
    assert_eq!(
        s.size("vertical.mp4"),
        (1080, 1920),
        "the active sequence's size"
    );

    s.ok(&["export", "--sequence", "1", "-o", "landscape.mp4"]);
    assert_eq!(
        s.size("landscape.mp4"),
        (320, 240),
        "--sequence picks the other timeline without switching"
    );
    // The explicit export did not change the stored active sequence.
    assert!(s.ok(&["sequence", "ls"]).contains("* #2"));
    assert!(s.ok(&["show"]).contains("#2 Vertical"), "{}", s.show());
    assert!(s.ok(&["show", "--sequence", "1"]).contains("320×240"));
}

#[test]
fn sequence_derive_copies_the_timeline_and_keeps_edits_separate() {
    let s = Sandbox::new();
    s.base();
    let before: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    let source_tracks = before["sequences"][0]["timeline"]["tracks"].clone();
    s.ok(&[
        "annotation",
        "add",
        "--expect",
        "cam",
        "--timeline",
        "--at",
        "1",
        "--asset",
        "1",
    ]);

    s.ok(&[
        "sequence",
        "derive",
        "--from",
        "1",
        "--name",
        "Vertical",
        "--size",
        "1080x1920",
        "--fps",
        "24/1",
    ]);
    let list = s.ok(&["sequence", "ls"]);
    assert!(list.contains("* #1"), "derive does not switch: {list}");
    assert!(list.contains("#2  Vertical"), "{list}");
    assert!(list.contains("1080×1920"), "{list}");

    let json: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    let derived = json["sequences"]
        .as_array()
        .expect("sequences")
        .iter()
        .find(|seq| seq["id"] == 2)
        .expect("derived sequence");
    assert_eq!(derived["origin"]["Derived"]["from"], 1);
    assert_eq!(derived["origin"]["Derived"]["spec"]["kind"], "copy");
    assert_eq!(derived["timeline"]["tracks"], source_tracks);
    assert_eq!(derived["fps"], "24/1");
    assert_eq!(derived["video"]["width"], 1080);
    assert_eq!(derived["video"]["height"], 1920);
    assert_eq!(derived["manual_edits"], 0);
    assert_eq!(derived["playhead"], "0/1");
    s.ok(&["export", "--sequence", "2", "-o", "vertical.mp4"]);
    assert_eq!(
        s.size("vertical.mp4"),
        (1080, 1920),
        "the derived canvas is the one exported"
    );
    let copied_checks = s.ok(&["annotation", "ls", "--sequence", "2"]);
    assert!(copied_checks.contains("expect"), "{copied_checks}");
    let check = s.ok(&["annotation", "check", "--report", "vertical.mp4"]);
    assert!(
        check.contains("1 check(s): 1 pass"),
        "the derived render inherits the source expectation: {check}"
    );

    // A derived sequence has its own timeline: deleting one of its copied
    // clips leaves the source untouched.
    s.ok(&["sequence", "use", "2"]);
    let copied = derived["timeline"]["tracks"][0]["segments"]
        .as_array()
        .expect("segments")
        .len();
    s.ok(&["delete", "--clip", "1"]);
    let after: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    assert_eq!(
        after["sequences"][0]["timeline"]["tracks"], source_tracks,
        "the source timeline is unchanged"
    );
    let derived_segments = after["sequences"][1]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .expect("derived segments")
        .len();
    assert_eq!(
        derived_segments, copied,
        "a delete leaves a gap, not a vanished row"
    );
    assert_ne!(
        after["sequences"][0]["timeline"],
        after["sequences"][1]["timeline"]
    );

    // A missing source is a fatal request, not a half-written project.
    let guard = s.read(P);
    let out = s.run(&["sequence", "derive", "--from", "99", "--name", "Nope"]);
    assert_eq!(out.status.code(), Some(1), "{}", merged(&out));
    assert!(merged(&out).contains("sequence #99"), "{}", merged(&out));
    assert_eq!(s.read(P), guard, "the refusal did not write the project");
}

#[test]
fn sequence_regenerate_refreshes_and_gates_manual_edits() {
    let s = Sandbox::new();
    s.base();
    s.ok(&[
        "annotation",
        "add",
        "--expect",
        "cam",
        "--timeline",
        "--at",
        "1",
        "--asset",
        "1",
    ]);
    s.ok(&[
        "sequence", "derive", "--from", "1", "--name", "Copy", "--size", "320x240", "--fps",
        "24/1", "--preset", "preview",
    ]);
    assert!(s.ok(&["sequence", "ls"]).contains("* #1"), "derive kept #1");

    // Change the source after the snapshot was taken.
    s.ok(&["split", "--at", "1"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    let source_segments = project["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .expect("segments")
        .len();

    // A manual edit on the copy blocks a plain regeneration.
    s.ok(&["sequence", "use", "2"]);
    s.ok(&["split", "--at", "3"]);
    s.ok(&["seek", "5"]);
    s.ok(&[
        "annotation",
        "add",
        "copy note",
        "--asset",
        "1",
        "--time",
        "0",
    ]);
    let guard = s.read(P);
    let refused = s.run(&["sequence", "regenerate", "2"]);
    assert_eq!(refused.status.code(), Some(1), "{}", merged(&refused));
    assert!(
        merged(&refused).contains("manual edit"),
        "{}",
        merged(&refused)
    );
    assert_eq!(s.read(P), guard, "the refusal did not write the project");

    // --force discards the copy's edit, refreshes the timeline and notes.
    s.ok(&["sequence", "regenerate", "2", "--force"]);
    let after: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    let copy = after["sequences"]
        .as_array()
        .expect("sequences")
        .iter()
        .find(|seq| seq["id"] == 2)
        .expect("copy");
    assert_eq!(
        copy["timeline"]["tracks"][0]["segments"]
            .as_array()
            .unwrap()
            .len(),
        source_segments
    );
    assert_eq!(copy["manual_edits"], 0);
    assert_eq!(after["active"], 2, "regeneration does not switch");
    assert_eq!(copy["fps"], "24/1", "the recorded --fps override survived");
    assert_eq!(copy["video"]["width"], 320);
    assert_eq!(copy["video"]["height"], 240);
    assert_eq!(
        copy["export_preset"], "preview",
        "the recorded --preset override survived"
    );
    assert_eq!(copy["playhead"], "5/1", "an in-range playhead is preserved");
    let annotations = s.ok(&["annotation", "ls", "--sequence", "2"]);
    assert_eq!(
        annotations.matches("note").count(),
        0,
        "force dropped the target note: {annotations}"
    );
    assert!(
        annotations.contains("expect"),
        "the source expectation was refreshed: {annotations}"
    );

    // No undo entry: the stack was reset, not recorded into.
    let undo = s.run(&["undo"]);
    assert!(!undo.status.success(), "{}", merged(&undo));
    assert!(
        merged(&undo).contains("nothing to undo"),
        "{}",
        merged(&undo)
    );

    // A source preset change does not erase the copy's recorded override;
    // without manual edits no force is needed.
    s.ok(&["sequence", "preset", "1", "max"]);
    s.ok(&["sequence", "regenerate", "2"]);
    let after: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    let copy = after["sequences"]
        .as_array()
        .expect("sequences")
        .iter()
        .find(|seq| seq["id"] == 2)
        .expect("copy");
    assert_eq!(
        copy["export_preset"], "preview",
        "an explicit derive preset is not replaced by the source's current tier"
    );

    // A root sequence is a typed refusal.
    let out = s.run(&["sequence", "regenerate", "1"]);
    assert_eq!(out.status.code(), Some(1), "{}", merged(&out));
    assert!(
        merged(&out).contains("has no source sequence"),
        "{}",
        merged(&out)
    );
}

#[test]
fn a_note_only_copy_arms_the_regeneration_gate() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["sequence", "derive", "--from", "1", "--name", "Copy"]);
    s.ok(&["sequence", "use", "2"]);
    // A note is manual work even though the timeline is untouched.
    s.ok(&[
        "annotation",
        "add",
        "keep me",
        "--asset",
        "1",
        "--time",
        "0",
    ]);
    let guard = s.read(P);
    let refused = s.run(&["sequence", "regenerate", "2"]);
    assert_eq!(refused.status.code(), Some(1), "{}", merged(&refused));
    assert!(
        merged(&refused).contains("manual edit"),
        "{}",
        merged(&refused)
    );
    assert_eq!(s.read(P), guard, "the refusal did not write the project");

    // Force drops the note and says the edit was discarded, not refreshed.
    let forced = s.ok(&["sequence", "regenerate", "2", "--force"]);
    assert!(forced.contains("manual edit"), "{forced}");
    let annotations = s.ok(&["annotation", "ls", "--sequence", "2"]);
    assert_eq!(
        annotations.matches("note").count(),
        0,
        "force dropped the copy's note: {annotations}"
    );
}

#[test]
fn sequence_presets_default_the_export_tier_and_survive_derive() {
    let s = Sandbox::new();
    s.base();

    let list = s.ok(&["sequence", "ls"]);
    assert!(list.contains("preset balanced"), "{list}");
    s.ok(&["sequence", "preset", "1", "max"]);
    let list = s.ok(&["sequence", "ls"]);
    assert!(list.contains("preset max"), "{list}");
    let json: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    assert_eq!(json["sequences"][0]["export_preset"], "max");

    // No `--preset`: the sequence's tier. An explicit flag still wins.
    let summary = s.ok(&["export", "-o", "sequence-tier.mp4"]);
    assert!(summary.contains("· max"), "{summary}");
    let summary = s.ok(&["export", "-o", "explicit-tier.mp4", "--preset", "balanced"]);
    assert!(summary.contains("· balanced"), "{summary}");

    s.ok(&["sequence", "add", "Fast", "--preset", "preview"]);
    s.ok(&["sequence", "derive", "--from", "1", "--name", "Copy"]);
    s.ok(&[
        "sequence",
        "derive",
        "--from",
        "1",
        "--name",
        "CopyPreview",
        "--preset",
        "preview",
    ]);
    let json: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    let preset = |id: u64| {
        json["sequences"]
            .as_array()
            .expect("sequences")
            .iter()
            .find(|seq| seq["id"] == id)
            .unwrap_or_else(|| panic!("sequence #{id}"))["export_preset"]
            .clone()
    };
    assert_eq!(preset(2), "preview", "add stores an explicit tier");
    assert_eq!(preset(3), "max", "derive copies the source tier");
    assert_eq!(preset(4), "preview", "derive --preset overrides");

    // `--sequence N` resolves N's tier, not the active sequence's.
    let summary = s.ok(&["export", "--sequence", "4", "-o", "copy-tier.mp4"]);
    assert!(summary.contains("· preview"), "{summary}");
}

#[test]
fn sequence_preset_pins_inherits_and_repairs_a_legacy_derived_copy() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["sequence", "preset", "1", "max"]);
    s.ok(&["sequence", "derive", "--from", "1", "--name", "Copy"]);
    let sequence = |s: &Sandbox, id: u64| -> serde_json::Value {
        let json: serde_json::Value =
            serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
        json["sequences"]
            .as_array()
            .expect("sequences")
            .iter()
            .find(|seq| seq["id"] == id)
            .unwrap_or_else(|| panic!("sequence #{id}"))
            .clone()
    };
    assert_eq!(
        sequence(&s, 2)["origin"]["Derived"]["spec"],
        json!({"kind": "copy"})
    );

    // Pin the copy, then change the source: the pin survives regeneration.
    s.ok(&["sequence", "preset", "2", "preview"]);
    assert_eq!(sequence(&s, 2)["export_preset"], "preview");
    assert_eq!(
        sequence(&s, 2)["origin"]["Derived"]["spec"],
        json!({"kind": "copy", "preset": "preview"})
    );
    s.ok(&["sequence", "preset", "1", "balanced"]);
    s.ok(&["sequence", "regenerate", "2", "--force"]);
    assert_eq!(
        sequence(&s, 2)["export_preset"],
        "preview",
        "the recorded pin survives a source change"
    );

    // Inherit drops it and follows the source; a one-time `--preset` repair
    // re-pins the copy in the regenerated spec.
    s.ok(&["sequence", "preset", "2", "--inherit"]);
    assert_eq!(sequence(&s, 2)["export_preset"], "balanced");
    assert_eq!(
        sequence(&s, 2)["origin"]["Derived"]["spec"],
        json!({"kind": "copy"})
    );
    s.ok(&["sequence", "regenerate", "2", "--force", "--preset", "max"]);
    assert_eq!(sequence(&s, 2)["export_preset"], "max");
    assert_eq!(
        sequence(&s, 2)["origin"]["Derived"]["spec"],
        json!({"kind": "copy", "preset": "max"})
    );
    s.ok(&["sequence", "preset", "1", "preview"]);
    s.ok(&["sequence", "regenerate", "2", "--force"]);
    assert_eq!(
        sequence(&s, 2)["export_preset"],
        "max",
        "the repaired pin holds"
    );

    // A hand-written legacy copy without `preset` is repaired once.
    s.ok(&["sequence", "derive", "--from", "1", "--name", "Legacy"]);
    assert_eq!(
        sequence(&s, 3)["origin"]["Derived"]["spec"],
        json!({"kind": "copy"})
    );
    s.ok(&["sequence", "regenerate", "3", "--preset", "balanced"]);
    assert_eq!(sequence(&s, 3)["export_preset"], "balanced");
    assert_eq!(
        sequence(&s, 3)["origin"]["Derived"]["spec"],
        json!({"kind": "copy", "preset": "balanced"})
    );

    // `--preset` and `--inherit` conflict; a root sequence cannot inherit.
    for argv in [
        &[
            "sequence",
            "regenerate",
            "2",
            "--preset",
            "max",
            "--inherit",
        ][..],
        &["sequence", "preset", "2", "max", "--inherit"][..],
    ] {
        let out = s.run(argv);
        assert!(!out.status.success(), "{argv:?} must be refused");
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(text.contains("cannot be used with"), "{argv:?}: {text}");
    }
    let root = s.run(&["sequence", "preset", "1", "--inherit"]);
    assert!(!root.status.success(), "root inherit must be refused");
    assert!(
        format!(
            "{}{}",
            String::from_utf8_lossy(&root.stdout),
            String::from_utf8_lossy(&root.stderr)
        )
        .contains("has no source sequence"),
        "root inherit names the cause"
    );
}

#[test]
fn sequence_add_rejects_a_non_positive_frame_rate() {
    let s = Sandbox::new();
    s.base();
    let out = s.run(&["sequence", "add", "Bad", "--fps", "0"]);
    assert!(!out.status.success(), "--fps 0 must be refused");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.contains("positive"), "{text}");
    assert!(!text.contains("panicked"), "{text}");
    assert_eq!(s.ok(&["sequence", "ls"]).matches("#").count(), 1);
    // A zero-rate property in the file is rejected on load, not a later panic.
    let mut project: serde_json::Value = serde_json::from_str(&s.ok(&["show", "--json"])).unwrap();
    project["sequences"][0]["fps"] = serde_json::json!("0/1");
    s.write(P, &serde_json::to_string_pretty(&project).unwrap());
    for argv in [&["show"][..], &["seek", "1"][..]] {
        let out = s.run(argv);
        assert!(!out.status.success(), "{argv:?} must reject the file");
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(text.contains("non-positive"), "{argv:?}: {text}");
        assert!(!text.contains("panicked"), "{argv:?}: {text}");
    }
}

#[test]
fn sequence_audio_settings_round_trip_and_undo() {
    let s = Sandbox::new();
    s.base();

    // Defaults are off/zero, and reading them is a no-op command.
    let shown = s.ok(&["sequence", "audio"]);
    assert!(shown.contains("normalize off"), "{shown}");
    assert!(shown.contains("fade-in 0 s"), "{shown}");

    s.ok(&[
        "sequence",
        "audio",
        "--normalize",
        "--fade-in",
        "0.5",
        "--fade-out",
        "1",
    ]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(project["sequences"][0]["audio"]["normalize"], true);
    assert_eq!(project["sequences"][0]["audio"]["fade_in"], "1/2");
    assert_eq!(project["sequences"][0]["audio"]["fade_out"], "1/1");
    assert!(
        s.ok(&["sequence", "ls"]).contains("audio normalize on"),
        "the listing exposes the setting"
    );
    assert!(
        s.show().contains("audio normalize on"),
        "the show header exposes the setting:\n{}",
        s.show()
    );

    // One undo restores defaults, redo brings the setting back.
    s.ok(&["undo"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(project["sequences"][0]["audio"]["normalize"], false);
    assert_eq!(project["sequences"][0]["audio"]["fade_in"], "0/1");
    s.ok(&["redo"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(project["sequences"][0]["audio"]["normalize"], true);

    // A negative fade is refused by the time parser, not clamped silently.
    let out = s.run(&["sequence", "audio", "--fade-in", "-1"]);
    assert!(!out.status.success(), "--fade-in -1 must be refused");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.contains("fade-in"), "{text}");
    assert!(!text.contains("panicked"), "{text}");
}

#[test]
fn show_json_does_not_rewrite_the_active_sequence() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["sequence", "add", "Second"]);
    let before: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let out = s.run(&["show", "--json", "--sequence", "1"]);
    assert!(!out.status.success(), "--json and --sequence conflict");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.contains("omit --sequence"), "{text}");
    let after: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(before, after, "the rejected command changed the file");
}

#[test]
fn cli_undo_follows_the_active_sequence() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["split", "--at", "1"]);

    let segments = |s: &Sandbox| {
        let project: serde_json::Value =
            serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
        let active = project["active"].as_u64().expect("active");
        project["sequences"]
            .as_array()
            .unwrap()
            .iter()
            .find(|sequence| sequence["id"].as_u64() == Some(active))
            .unwrap()["timeline"]["tracks"][0]["segments"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!(segments(&s), 4, "the split landed on sequence 1");

    s.ok(&["sequence", "add", "Second"]);
    s.ok(&["sequence", "use", "2"]);
    let refused = s.run(&["undo"]);
    assert!(!refused.status.success(), "nothing to undo on sequence 2");
    assert_eq!(segments(&s), 0, "sequence 2 is still empty");

    s.ok(&["sequence", "use", "1"]);
    s.ok(&["undo"]);
    assert_eq!(
        segments(&s),
        3,
        "undo on sequence 1 replayed its own split only"
    );
}

#[test]
fn sequence_canvas_presets_name_the_size() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["sequence", "add", "Vertical", "--canvas", "9x16"]);
    s.ok(&[
        "sequence", "derive", "--from", "1", "--name", "Feed", "--canvas", "4x5",
    ]);

    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    let sequences = project["sequences"].as_array().expect("sequences");
    let vertical = sequences
        .iter()
        .find(|seq| seq["name"] == "Vertical")
        .expect("Vertical");
    assert_eq!(vertical["video"]["width"], 1080);
    assert_eq!(vertical["video"]["height"], 1920);
    let feed = sequences
        .iter()
        .find(|seq| seq["name"] == "Feed")
        .expect("Feed");
    assert_eq!(feed["video"]["width"], 1080);
    assert_eq!(feed["video"]["height"], 1350);

    let conflict = s.run(&[
        "sequence", "add", "Bad", "--canvas", "9x16", "--width", "100",
    ]);
    assert_eq!(conflict.status.code(), Some(2), "{}", merged(&conflict));
    let conflict = s.run(&[
        "sequence", "derive", "--from", "1", "--name", "Bad", "--canvas", "9x16", "--size",
        "100x100",
    ]);
    assert_eq!(conflict.status.code(), Some(2), "{}", merged(&conflict));
}

#[test]
fn sequence_fit_round_trips_and_derives() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["sequence", "add", "Vertical", "--fit", "contain"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    let vertical = project["sequences"]
        .as_array()
        .expect("sequences")
        .iter()
        .find(|seq| seq["name"] == "Vertical")
        .expect("Vertical");
    assert_eq!(vertical["fit"], "contain", "the add flag reaches the model");

    s.ok(&["sequence", "fit", "2", "cover"]);

    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    let sequences = project["sequences"].as_array().expect("sequences");
    let vertical = sequences
        .iter()
        .find(|seq| seq["name"] == "Vertical")
        .expect("Vertical");
    assert_eq!(vertical["fit"], "cover");

    s.ok(&[
        "sequence", "derive", "--from", "1", "--name", "Copy", "--fit", "contain",
    ]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    let copy = project["sequences"]
        .as_array()
        .expect("sequences")
        .iter()
        .find(|seq| seq["name"] == "Copy")
        .expect("Copy");
    assert_eq!(copy["fit"], "contain");
    assert_eq!(
        copy["origin"]["Derived"]["spec"]["fit"], "contain",
        "an explicit derive fit is recorded for regeneration"
    );

    let bad = s.run(&["sequence", "fit", "1", "zoom"]);
    assert_eq!(bad.status.code(), Some(2), "{}", merged(&bad));
}

#[test]
fn sequence_audio_source_sets_and_validates() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["sequence", "audio-source", "1", "tracks"]);
    let json: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    assert_eq!(json["sequences"][0]["audio_source"], "tracks");
    assert!(s.ok(&["sequence", "ls"]).contains("sound tracks"));

    let refused = s.run(&["sequence", "audio-source", "1", "both"]);
    assert_eq!(
        refused.status.code(),
        Some(2),
        "clap parses the source like fit: {}",
        String::from_utf8_lossy(&refused.stderr)
    );
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("invalid value"),
        "{}",
        String::from_utf8_lossy(&refused.stderr)
    );
}

// The CLI list matches the switcher: sorted by name, ids unchanged.
#[test]
fn sequence_ls_sorts_by_name() {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&["sequence", "add", "zeta"]);
    s.ok(&["sequence", "add", "Alpha"]);
    s.ok(&["sequence", "add", "beta"]);
    let list = s.ok(&["sequence", "ls"]);
    let pos = |name: &str| list.find(name).unwrap_or_else(|| panic!("{name}: {list}"));
    assert!(
        pos("Alpha") < pos("beta")
            && pos("beta") < pos("Sequence 1")
            && pos("Sequence 1") < pos("zeta"),
        "{list}"
    );
}
