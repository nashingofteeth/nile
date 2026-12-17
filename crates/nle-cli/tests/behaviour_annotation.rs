//! Behaviour: source/timeline annotations, checks and expectation guards.
//!

mod common;

use common::*;

#[test]
fn annotations_attach_to_source_and_survive_edits() {
    let s = Sandbox::new();
    s.base();
    s.ok(&[
        "annotation",
        "add",
        "check the cut",
        "--asset",
        "1",
        "--time",
        "1",
    ]);
    let listing = s.ok(&["annotation", "ls"]);
    assert!(listing.contains("check the cut"), "{listing}");
    assert!(listing.contains("[open]"), "{listing}");
    assert!(listing.contains("asset #1 @ 1 s"), "{listing}");

    let anchor = |s: &Sandbox| -> serde_json::Value {
        serde_json::from_str::<serde_json::Value>(&s.ok(&["show", "--json"])).unwrap()["annotations"]
            [0]["anchor"]
            .clone()
    };
    let before = anchor(&s);

    // A source anchor is a media time: splitting the timeline cannot move it.
    s.ok(&["split", "--at", "1"]);
    assert_eq!(anchor(&s), before, "split left the source anchor alone");

    s.ok(&["annotation", "resolve", "1"]);
    assert!(s.ok(&["annotation", "ls"]).contains("[resolved]"));
    s.ok(&["undo"]);
    assert!(
        s.ok(&["annotation", "ls"]).contains("[open]"),
        "undo reopens it"
    );

    s.ok(&["annotation", "rm", "1"]);
    assert!(s.ok(&["annotation", "ls"]).contains("no annotations"));
    s.ok(&["undo"]);
    assert!(
        s.ok(&["annotation", "ls"]).contains("check the cut"),
        "undo restores a removed note"
    );
}

#[test]
fn timeline_annotations_follow_their_clip_across_edits() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["annotation", "add", "pin", "--timeline", "--at", "1"]);
    assert!(s.ok(&["annotation", "ls"]).contains("timeline 1 s"));

    // A ripple gap moves the material (and the note) one second right.
    s.ok(&["gap", "--at", "0", "--frames", "30"]);
    assert!(
        s.ok(&["annotation", "ls"]).contains("timeline 2 s"),
        "the note follows the clip"
    );
    s.ok(&["undo"]);
    assert!(s.ok(&["annotation", "ls"]).contains("timeline 1 s"));

    // Split at the note: the right piece owns source 1, so the anchor moves
    // to it without changing the timeline position.
    s.ok(&["split", "--at", "1"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let anchor = &project["annotations"][0]["anchor"];
    let piece = anchor["start"]["clip"].as_u64().expect("clip id");
    assert_ne!(piece, 1, "the note re-anchored to the split-off piece");
    assert_eq!(anchor["start"]["source"], "1/1");
    assert!(s.ok(&["annotation", "ls"]).contains("timeline 1 s"));

    // Deleting the clip drops the note; the one-shot edit reports it, and
    // undo brings both back.
    let dropped = s.ok(&["delete", "--clip", &piece.to_string()]);
    assert!(dropped.contains("dropped annotation"), "{dropped}");
    assert!(s.ok(&["annotation", "ls"]).contains("no annotations"));
    s.ok(&["undo"]);
    assert!(s.ok(&["annotation", "ls"]).contains("timeline 1 s"));
}

#[test]
fn timeline_ranges_follow_ripples_and_drop_with_a_clip() {
    let s = Sandbox::new();
    s.base();
    s.ok(&[
        "annotation",
        "add",
        "span",
        "--timeline",
        "--at",
        "0.5",
        "--to",
        "3.5",
    ]);
    let listing = s.ok(&["annotation", "ls"]);
    assert!(listing.contains("timeline 0.5–3.5 s"), "{listing}");

    s.ok(&["gap", "--at", "0", "--frames", "30"]);
    assert!(
        s.ok(&["annotation", "ls"]).contains("timeline 1.5–4.5 s"),
        "both endpoints follow the ripple"
    );
    s.ok(&["undo"]);
    assert!(s.ok(&["annotation", "ls"]).contains("timeline 0.5–3.5 s"));

    // The range ends in the green clip; deleting it drops the whole note.
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let end_clip = project["annotations"][0]["anchor"]["end"]["clip"]
        .as_u64()
        .expect("end clip");
    let dropped = s.ok(&["delete", "--clip", &end_clip.to_string()]);
    assert!(dropped.contains("dropped annotation"), "{dropped}");
    assert!(s.ok(&["annotation", "ls"]).contains("no annotations"));
    s.ok(&["undo"]);
    assert!(s.ok(&["annotation", "ls"]).contains("timeline 0.5–3.5 s"));
}

#[test]
fn a_range_end_on_a_cut_belongs_to_the_left_clip() {
    let s = Sandbox::new();
    s.base(); // red 0–2, green 2–4, blue 4–6
    s.ok(&[
        "annotation",
        "add",
        "cut",
        "--timeline",
        "--at",
        "0.5",
        "--to",
        "2",
    ]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let clips = project["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .unwrap();
    let left = clips[0]["Clip"]["id"].as_u64().expect("left clip");
    let right = clips[1]["Clip"]["id"].as_u64().expect("right clip");
    let anchor = &project["annotations"][0]["anchor"];
    assert_eq!(anchor["end"]["clip"], left, "the cut end binds left");
    assert_eq!(anchor["end"]["source"], "2/1");

    // Deleting the right clip leaves the left tail (and the note) intact.
    s.ok(&["delete", "--clip", &right.to_string()]);
    assert!(
        s.ok(&["annotation", "ls"]).contains("timeline 0.5–2 s"),
        "the note belongs to the surviving left clip"
    );
    s.ok(&["undo"]);

    // Deleting the left clip drops it.
    let dropped = s.ok(&["delete", "--clip", &left.to_string()]);
    assert!(dropped.contains("dropped annotation"), "{dropped}");
    assert!(s.ok(&["annotation", "ls"]).contains("no annotations"));
    s.ok(&["undo"]);
    assert!(s.ok(&["annotation", "ls"]).contains("timeline 0.5–2 s"));
}

#[test]
fn markers_add_at_a_point_or_range_and_keep_their_title() {
    let s = Sandbox::new();
    s.base(); // red 0–2, green 2–4, blue 4–6
    s.ok(&[
        "annotation",
        "add",
        "--marker",
        "Intro",
        "--timeline",
        "--at",
        "1",
    ]);
    s.ok(&["annotation", "add", "--marker", "--timeline", "--at", "2.5"]);
    s.ok(&[
        "annotation",
        "add",
        "--marker",
        "Act 2",
        "--timeline",
        "--at",
        "3",
        "--to",
        "5",
    ]);

    let listing = s.ok(&["annotation", "ls"]);
    assert!(listing.contains("marker"), "{listing}");
    assert!(listing.contains("Intro"), "{listing}");
    assert!(listing.contains("sequence 1 s"), "{listing}");
    assert!(listing.contains("sequence 2.5 s"), "{listing}");
    assert!(listing.contains("timeline 3–5 s"), "{listing}");

    // A bare marker stays the old on-disk shape; a titled one carries text.
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(
        project["annotations"][0]["kind"],
        serde_json::json!({"kind": "marker", "text": "Intro"})
    );
    assert_eq!(
        project["annotations"][1]["kind"],
        serde_json::json!({"kind": "marker"})
    );

    // Point markers follow the timeline span a ripple inserts: a gap at 0
    // moves both +1 s. The range marker keeps its clip-relative endpoints,
    // so it also slides with the material.
    s.ok(&["gap", "--at", "0", "--frames", "30"]);
    let shifted = s.ok(&["annotation", "ls"]);
    assert!(shifted.contains("sequence 2 s"), "{shifted}");
    assert!(shifted.contains("sequence 3.5 s"), "{shifted}");
    assert!(shifted.contains("timeline 4–6 s"), "{shifted}");
    s.ok(&["undo"]);
    let restored = s.ok(&["annotation", "ls"]);
    assert!(restored.contains("sequence 1 s"), "{restored}");
    assert!(restored.contains("sequence 2.5 s"), "{restored}");
    assert!(restored.contains("timeline 3–5 s"), "{restored}");
}

#[test]
fn annotation_check_passes_a_matching_render_and_fails_a_wrong_camera() {
    let s = Sandbox::new();
    s.base(); // red 0–2, green 2–4, blue 4–6 at 30 fps
    s.ok(&[
        "annotation",
        "add",
        "--expect",
        "cam",
        "--timeline",
        "--at",
        "0.5",
        "--to",
        "1.5",
        "--asset",
        "1",
    ]);
    let listing = s.ok(&["annotation", "ls"]);
    assert!(listing.contains("expect"), "{listing}");
    assert!(listing.contains("cam"), "{listing}");
    s.export("out.mp4");

    let out = s.run(&["annotation", "check", "--report", "out.mp4"]);
    assert!(
        out.status.success(),
        "a matching cam passes:\n{}",
        merged(&out)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains('✓'), "{text}");
    assert!(
        text.contains("1 check(s): 1 pass, 0 fail, 0 unverifiable"),
        "{text}"
    );

    // The other camera fails at the first checked frame, and `--json` still
    // prints the whole report when the exit code is 1.
    s.ok(&["annotation", "rm", "1"]);
    s.ok(&[
        "annotation",
        "add",
        "--expect",
        "cam",
        "--timeline",
        "--at",
        "0.5",
        "--to",
        "1.5",
        "--asset",
        "2",
    ]);
    let out = s.run(&["annotation", "check", "--report", "out.mp4", "--json"]);
    assert_eq!(out.status.code(), Some(1), "{}", merged(&out));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("json on exit 1: {e}\n{}", merged(&out)));
    assert_eq!(report["summary"]["fail"], 1, "{report}");
    let detail = report["checks"][0]["detail"].as_str().expect("detail");
    assert!(detail.contains("frame 15"), "{detail}");
    assert!(detail.contains("asset #1"), "{detail}");
}

#[test]
fn annotation_add_help_and_default_agree_on_zero_min_confidence() {
    let s = Sandbox::new();
    s.base(); // red 0–2, green 2–4, blue 4–6 at 30 fps

    // The doc comment is the help text, so a promised default that the
    // mapping does not take makes the check look stricter than it is. Scope
    // the assertion to this flag: the help also prints `(default 0)` for
    // `--tolerance-frames`, so a bare substring would pass by coincidence.
    let help = s.ok(&["annotation", "add", "--help"]);
    assert!(
        help.contains("subject-in-frame: lowest box confidence to count (0..=1, default 0)"),
        "{help}"
    );

    // Omitted `--min-confidence` must reach the model as 0.0: every box the
    // detector retained counts (the product's own floor belongs to analysis).
    s.ok(&[
        "annotation",
        "add",
        "--expect",
        "subject-in-frame",
        "--timeline",
        "--at",
        "0.5",
        "--asset",
        "1",
        "--product",
        "a1-0000000000000000",
        "--label",
        "face",
    ]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("show --json");
    let expect = &project["annotations"][0]["kind"]["expect"];
    assert_eq!(expect["check"], "subject_in_frame", "{expect}");
    assert_eq!(expect["min_confidence"], 0.0, "{expect}");
}

#[test]
fn annotation_check_models_work_in_frame_on_a_cover_fit() {
    let s = Sandbox::new();
    s.base();
    // A right-half crop fails on the right margin. The base source and canvas
    // are both 320x240 (4:3), so `cover` is a no-op here and the same fail
    // applies — no longer "unverifiable".
    s.ok(&["effect", "crop", "--clip", "1", "--x", "50", "--w", "50"]);
    s.ok(&[
        "annotation",
        "add",
        "--expect",
        "work-in-frame",
        "--timeline",
        "--at",
        "0.5",
        "--to",
        "1.5",
    ]);

    s.export("stretch.mp4");
    let out = s.run(&["annotation", "check", "--report", "stretch.mp4", "--json"]);
    assert_eq!(out.status.code(), Some(1), "{}", merged(&out));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["summary"]["fail"], 1, "{report}");

    s.ok(&["sequence", "fit", "1", "cover"]);
    s.export("cover.mp4");
    let out = s.run(&["annotation", "check", "--report", "cover.mp4", "--json"]);
    assert_eq!(out.status.code(), Some(1), "{}", merged(&out));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["summary"]["fail"], 1, "{report}");
    let detail = report["checks"][0]["detail"].as_str().expect("detail");
    assert!(detail.contains("margin"), "{detail}");
}

/// A cover sequence scales a 4:3 source to fill a 16:9 canvas and crops the
/// top/bottom. A keyed crop is a canvas-space window like a static crop: it is
/// placed on the source canvas first and the cover fit then centre-crops that
/// canvas, so a window in the cropped-away top band loses the margin.
#[test]
fn work_in_frame_judges_a_cover_keyed_crop_in_canvas_space() {
    let s = Sandbox::new();
    s.base();
    s.ok(&[
        "sequence", "derive", "--from", "1", "--name", "Cover", "--size", "640x360", "--fit",
        "cover",
    ]);
    s.ok(&["sequence", "use", "2"]);
    s.ok(&[
        "effect", "crop", "--clip", "1", "--x", "10", "--y", "20", "--w", "50", "--h", "60",
    ]);
    s.ok(&[
        "effect", "crop", "--clip", "1", "--at", "0", "--x", "10", "--y", "20", "--w", "50", "--h",
        "60",
    ]);
    s.ok(&[
        "annotation",
        "add",
        "--expect",
        "work-in-frame",
        "--timeline",
        "--at",
        "0",
        "--to",
        "1",
    ]);

    s.export("cover-keyed.mp4");
    let outcome = s.ok(&["annotation", "check", "--report", "cover-keyed.mp4"]);
    assert!(outcome.contains("work_in_frame"), "{outcome}");
    assert!(outcome.contains("1 pass"), "{outcome}");

    // Source y 0..20% lies in the cover fit's cropped-away top band, so the
    // window touches the canvas edge and fails the 5% margin.
    s.ok(&[
        "effect", "crop", "--clip", "1", "--at", "0", "--x", "10", "--y", "0", "--w", "50", "--h",
        "20",
    ]);
    s.export("cover-keyed-top.mp4");
    let out = s.run(&[
        "annotation",
        "check",
        "--report",
        "cover-keyed-top.mp4",
        "--json",
    ]);
    assert_eq!(out.status.code(), Some(1), "{}", merged(&out));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["summary"]["fail"], 1, "{report}");
    let detail = report["checks"][0]["detail"].as_str().expect("detail");
    assert!(detail.contains("margin"), "{detail}");
}

/// `crop-stable` is the in-tree crop probe: it reads the authored pass plan
/// (the same `crop_passes` the exporter formats), not the rendered pixels. A
/// keyed crop that pans 10%→50% in one second moves 40 %/s and fails a 25 %/s
/// budget; the same key slowed to 5 %/s passes after a fresh export. A keyed
/// crop is never sampled as if it were source.
#[test]
fn annotation_check_crop_stable_reads_the_authored_plan() {
    let s = Sandbox::new();
    s.base(); // red 0–2, green 2–4, blue 4–6 at 30 fps
    s.ok(&[
        "effect", "crop", "--clip", "1", "--x", "10", "--y", "10", "--w", "50", "--h", "50",
    ]);
    s.ok(&[
        "effect", "crop", "--clip", "1", "--at", "1", "--x", "50", "--y", "10", "--w", "50", "--h",
        "50",
    ]);
    s.ok(&[
        "annotation",
        "add",
        "--expect",
        "crop-stable",
        "--max-move",
        "25",
        "--timeline",
        "--at",
        "0.25",
        "--to",
        "0.75",
    ]);

    s.export("fast.mp4");
    let out = s.run(&["annotation", "check", "--report", "fast.mp4", "--json"]);
    assert_eq!(out.status.code(), Some(1), "{}", merged(&out));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["summary"]["fail"], 1, "{report}");
    let detail = report["checks"][0]["detail"].as_str().expect("detail");
    assert!(detail.contains("crop moves"), "{detail}");
    assert!(detail.contains("40.00 %/s"), "{detail}");

    // The same key slowed to 15% over one second is 5 %/s: re-export and pass.
    s.ok(&[
        "effect", "crop", "--clip", "1", "--at", "1", "--x", "15", "--y", "10", "--w", "50", "--h",
        "50",
    ]);
    s.export("slow.mp4");
    let out = s.run(&["annotation", "check", "--report", "slow.mp4", "--json"]);
    assert!(out.status.success(), "{}", merged(&out));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["summary"]["pass"], 1, "{report}");
}

#[test]
fn annotation_check_counts_unverifiable_and_resolved_failures_as_failed() {
    let s = Sandbox::new();
    s.base();
    // A transcript hash missing from the store cannot answer.
    s.ok(&[
        "annotation",
        "add",
        "--expect",
        "words-complete",
        "--timeline",
        "--at",
        "0.5",
        "--transcript",
        "t1-0000000000000000",
    ]);
    s.export("out.mp4");
    let out = s.run(&["annotation", "check", "--report", "out.mp4"]);
    assert_eq!(out.status.code(), Some(1), "{}", merged(&out));
    let text = merged(&out);
    assert!(text.contains('?'), "{text}");
    assert!(text.contains("unverifiable"), "{text}");

    // Resolving acknowledges a failure; it does not waive it.
    s.ok(&["annotation", "rm", "1"]);
    s.ok(&[
        "annotation",
        "add",
        "--expect",
        "cam",
        "--timeline",
        "--at",
        "0.5",
        "--asset",
        "2",
    ]);
    s.ok(&["annotation", "resolve", "1"]);
    let out = s.run(&["annotation", "check", "--report", "out.mp4"]);
    assert_eq!(out.status.code(), Some(1), "{}", merged(&out));
    let text = merged(&out);
    assert!(text.contains("[resolved]"), "{text}");
    assert!(text.contains("0 pass, 1 fail"), "{text}");
}

#[test]
fn annotation_check_narrows_to_ids_and_follows_the_reports_sequence() {
    let s = Sandbox::new();
    s.base();
    s.ok(&[
        "annotation",
        "add",
        "--expect",
        "cam",
        "--timeline",
        "--at",
        "0.5",
        "--asset",
        "1",
    ]);
    s.ok(&[
        "annotation",
        "add",
        "--expect",
        "cam",
        "--timeline",
        "--at",
        "0.5",
        "--asset",
        "2",
    ]);
    // A second, empty sequence becomes active: the report still names #1, so
    // its expectations are the ones checked.
    s.ok(&["sequence", "add", "Second"]);
    s.ok(&["sequence", "use", "2"]);
    s.ok(&["export", "--sequence", "1", "-o", "one.mp4"]);

    let out = s.run(&["annotation", "check", "--report", "one.mp4", "--id", "1"]);
    assert!(out.status.success(), "{}", merged(&out));
    let out = s.run(&["annotation", "check", "--report", "one.mp4", "--id", "2"]);
    assert_eq!(out.status.code(), Some(1), "{}", merged(&out));
    let out = s.run(&["annotation", "check", "--report", "one.mp4"]);
    assert_eq!(out.status.code(), Some(1), "both checks: {}", merged(&out));

    // `--report` takes the video or its sidecar.
    let out = s.run(&[
        "annotation",
        "check",
        "--report",
        "one.mp4.report.json",
        "--id",
        "1",
    ]);
    assert!(out.status.success(), "{}", merged(&out));

    // Asking for another sequence is a seam error (2), not a silent answer
    // about the wrong frame map; so is a missing report.
    let out = s.run(&[
        "annotation",
        "check",
        "--report",
        "one.mp4",
        "--sequence",
        "2",
    ]);
    assert_eq!(out.status.code(), Some(2), "{}", merged(&out));
    let out = s.run(&["annotation", "check", "--report", "nope.mp4"]);
    assert_eq!(out.status.code(), Some(2), "{}", merged(&out));
}

#[test]
fn an_expectation_selector_guards_media_and_group_removal() {
    let s = Sandbox::new();
    s.base(); // red/green/blue on the timeline, assets #1–#3
    s.ok(&["import", "tiny.mp4"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let tiny = project["media"]
        .as_array()
        .expect("media")
        .iter()
        .find(|asset| {
            asset["path"]
                .as_str()
                .is_some_and(|path| path.ends_with("tiny.mp4"))
        })
        .and_then(|asset| asset["id"].as_u64())
        .expect("tiny.mp4 is pooled");
    let tiny_id = tiny;
    let tiny = tiny.to_string();
    let pooled_ids = || -> Vec<u64> {
        let project: serde_json::Value =
            serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
        project["media"]
            .as_array()
            .expect("media")
            .iter()
            .filter_map(|asset| asset["id"].as_u64())
            .collect()
    };

    // The asset is pool-only (not on any timeline), but the check names it.
    s.ok(&[
        "annotation",
        "add",
        "--expect",
        "cam",
        "--timeline",
        "--at",
        "0.5",
        "--asset",
        &tiny,
    ]);
    // Resolving is not a waiver: a resolved check still holds the reference.
    s.ok(&["annotation", "resolve", "1"]);
    let err = s.err(&["media", "rm", &tiny]);
    let expected = format!("asset #{tiny} is used by annotation(s) [1]");
    assert!(err.contains(&expected), "{err}");
    assert!(err.contains("nile annotation rm"), "{err}");
    assert!(
        pooled_ids().contains(&tiny_id),
        "the refused asset is still pooled"
    );

    // The group equivalent: a group of pool-only parts named by a check.
    s.ok(&["import", "--group", "PAIR", "wide169.mp4", "video_only.mp4"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let group = project["groups"][0]["id"]
        .as_u64()
        .expect("group id")
        .to_string();
    s.ok(&[
        "annotation",
        "add",
        "--expect",
        "cam",
        "--timeline",
        "--at",
        "0.5",
        "--group",
        &group,
    ]);
    let err = s.err(&["group", "rm", &group]);
    let expected = format!("media group #{group} is used by annotation(s) [2]");
    assert!(err.contains(&expected), "{err}");
    assert!(s.ok(&["group", "ls"]).contains("PAIR"), "still present");

    s.ok(&["annotation", "rm", "2"]);
    s.ok(&["group", "rm", &group]);
    // The asset check remains and still blocks the pooled file.
    let err = s.err(&["media", "rm", &tiny]);
    assert!(
        err.contains(&format!("asset #{tiny} is used by annotation(s) [1]")),
        "{err}"
    );
    s.ok(&["annotation", "rm", "1"]);
    s.ok(&["media", "rm", &tiny]);
    assert!(!pooled_ids().contains(&tiny_id));
}

#[test]
fn annotation_check_refuses_an_id_that_selects_nothing() {
    let s = Sandbox::new();
    s.base();
    // #1 is an expectation on sequence #1; #2 is a note there.
    s.ok(&[
        "annotation",
        "add",
        "--expect",
        "cam",
        "--timeline",
        "--at",
        "0.5",
        "--asset",
        "1",
    ]);
    s.ok(&["annotation", "add", "pin", "--timeline", "--at", "1"]);
    // #3 is an expectation on another sequence.
    s.ok(&["sequence", "add", "Second", "--fps", "30/1"]);
    s.ok(&["sequence", "use", "2"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "2"]);
    s.ok(&[
        "annotation",
        "add",
        "--expect",
        "cam",
        "--timeline",
        "--at",
        "0.5",
        "--asset",
        "1",
    ]);
    s.ok(&["export", "--sequence", "1", "-o", "one.mp4"]);

    for id in ["99", "2", "3"] {
        let out = s.run(&["annotation", "check", "--report", "one.mp4", "--id", id]);
        assert_eq!(out.status.code(), Some(2), "id {id}: {}", merged(&out));
        let text = merged(&out);
        assert!(
            text.contains(&format!("no expectation with id #{id} on sequence #1")),
            "id {id}: {text}"
        );
    }
    // The real expectation still checks.
    let out = s.run(&["annotation", "check", "--report", "one.mp4", "--id", "1"]);
    assert!(out.status.success(), "{}", merged(&out));
}

#[test]
fn show_json_exposes_time_maps_and_groups() {
    let s = Sandbox::new();
    s.base();
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(
        project["version"],
        nle_core::project::PROJECT_VERSION,
        "the JSON names the build's project version"
    );
    assert_eq!(project["groups"], serde_json::json!([]));
    assert!(
        project.get("time_maps").is_none(),
        "plain show --json is the persisted project"
    );

    let with_maps: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json", "--maps"])).expect("project + maps");
    let maps = with_maps["time_maps"].as_array().expect("time maps");
    assert!(!maps.is_empty(), "the clips produce a map");
    assert_eq!(maps[0]["track_index"], 0);
    assert_eq!(maps[0]["asset"], 1);
    assert!(
        maps[0]["spans"]
            .as_array()
            .is_some_and(|spans| !spans.is_empty())
    );

    // A group referencing a pooled asset round-trips through show.
    let mut with_group = project.clone();
    with_group["groups"] = serde_json::json!([{
        "id": 1,
        "name": "CAM 3",
        "parts": [{
            "asset": 1,
            "group_start": "0/1",
            "file_start": "0/1",
            "duration": "2/1"
        }]
    }]);
    s.write(P, &serde_json::to_string_pretty(&with_group).unwrap());
    let shown: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(shown["groups"][0]["name"], "CAM 3");
    assert!(s.ok(&["show"]).contains("group #1 CAM 3"));
    let maps: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json", "--maps"])).expect("project + maps");
    let group_maps = maps["group_maps"].as_array().expect("group maps");
    assert_eq!(group_maps[0]["group"], 1);
    assert_eq!(group_maps[0]["asset"], 1);
    assert!(
        group_maps[0]["spans"]
            .as_array()
            .is_some_and(|spans| !spans.is_empty())
    );
}

/// The CV work-in-frame check and the export graph must share the contain
/// mapping: a 4:3 picture on a 16:9 canvas is padded, and a crop that leaves
/// the 5% margin on the padded canvas must pass.
#[test]
fn work_in_frame_projects_through_the_contain_pad() {
    let s = Sandbox::new();
    s.base();
    s.ok(&[
        "sequence", "derive", "--from", "1", "--name", "Wide", "--size", "640x360", "--fit",
        "contain",
    ]);
    s.ok(&["sequence", "use", "2"]);
    s.ok(&[
        "effect", "crop", "--clip", "1", "--x", "0", "--y", "10", "--w", "50", "--h", "80",
    ]);
    s.export("wide.mp4");
    s.ok(&[
        "annotation",
        "add",
        "--expect",
        "work-in-frame",
        "--margin",
        "5",
        "--timeline",
        "--at",
        "0",
        "--to",
        "1",
    ]);
    s.export("wide-check.mp4");
    let outcome = s.ok(&["annotation", "check", "--report", "wide-check.mp4"]);
    assert!(outcome.contains("work_in_frame"), "{outcome}");
    assert!(outcome.contains("1 pass"), "{outcome}");
}

/// A sequence-level point marker is not owned by the clip under it: deleting
/// that clip leaves the marker at its timeline time.
#[test]
fn a_sequence_marker_survives_deleting_its_clip() {
    let s = Sandbox::new();
    s.base();
    s.ok(&[
        "annotation",
        "add",
        "--marker",
        "keep me",
        "--timeline",
        "--at",
        "1",
    ]);
    s.ok(&["delete", "--clip", "1"]);
    let listing = s.ok(&["annotation", "ls"]);
    assert!(listing.contains("sequence 1 s"), "{listing}");
    assert!(listing.contains("keep me"), "{listing}");
    s.ok(&["undo"]);
    assert!(s.ok(&["annotation", "ls"]).contains("sequence 1 s"));
}

/// Retitling replaces a marker's text without losing its id or anchor, and
/// undo restores the old title.
#[test]
fn a_marker_can_be_retitled_and_undone() {
    let s = Sandbox::new();
    s.base();
    s.ok(&[
        "annotation",
        "add",
        "--marker",
        "Intro",
        "--timeline",
        "--at",
        "1",
    ]);
    s.ok(&["annotation", "retitle", "1", "Renamed"]);
    let listing = s.ok(&["annotation", "ls"]);
    assert!(listing.contains("Renamed"), "{listing}");
    assert!(listing.contains("sequence 1 s"), "{listing}");
    s.ok(&["undo"]);
    let listing = s.ok(&["annotation", "ls"]);
    assert!(listing.contains("Intro"), "{listing}");
}

// A middle removal leaves pool ids [1, 3, 4]. Addressing asset 4 must use
// its id, not `media[4]` (out of bounds) or a renumbered slot.
#[test]
fn an_asset_id_hole_is_resolved_by_id_not_index() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4", "green.mp4", "blue.mp4", "seven.mp4"]);
    s.ok(&["media", "rm", "2"]);
    s.ok(&["annotation", "add", "hi", "--asset", "4", "--time", "1"]);
    let listing = s.ok(&["annotation", "ls"]);
    assert!(listing.contains("asset #4 @ 1 s"), "{listing}");
    let err = s.err(&["media", "rm", "4"]);
    assert!(err.contains("asset #4 is used"), "{err}");
}

/// A full-clip fade removes the clip segment, so a clip-relative note has no
/// source left to resolve against: it is dropped with a warning and undo
/// restores it with the clip. A sequence marker has no clip to lose.
#[test]
fn a_full_fade_drops_a_clip_relative_note_and_undo_restores_it() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["annotation", "add", "pin", "--timeline", "--at", "1"]);
    s.ok(&[
        "annotation",
        "add",
        "--marker",
        "keep",
        "--timeline",
        "--at",
        "1",
    ]);
    s.ok(&["delete", "--clip", "2"]); // red, gap 2-4, blue

    let message = s.ok(&["transition", "fade", "--at", "2", "--frames", "60"]);
    assert!(message.contains("dropped annotation"), "{message}");
    let listing = s.ok(&["annotation", "ls"]);
    assert!(
        !listing.contains("pin"),
        "the clip-relative note is gone: {listing}"
    );
    assert!(
        listing.contains("keep"),
        "the sequence marker survives: {listing}"
    );

    s.ok(&["undo"]);
    let listing = s.ok(&["annotation", "ls"]);
    assert!(listing.contains("pin"), "undo restores the note: {listing}");
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let segments = project["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .expect("segments");
    assert!(
        segments
            .iter()
            .any(|s| s.get("Clip").is_some_and(|c| c["id"] == 1)),
        "and its clip: {segments:?}"
    );
}
