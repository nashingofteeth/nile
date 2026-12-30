//! Behaviour: the core edit verbs — trim, gap, delete, paste and retime.
//!

mod common;

use common::*;

#[test]
fn split_and_ripple_delete() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["split", "--at", "1"]);
    s.ok(&["delete", "--clip", "1", "--ripple"]);
    s.export("b.mp4");
    s.assert_px("b.mp4", 0.5, RED, "the red half survives");
    s.assert_px("b.mp4", 2.0, GREEN, "green slid left");
    s.assert_dur("b.mp4", 5.0, "5 s");
}

#[test]
fn range_actions_round_trip_through_the_cli() {
    let s = Sandbox::new();
    s.base(); // red 0–2, green 2–4, blue 4–6
    s.ok(&["yank", "--from-seg", "0", "--to-seg", "1"]);
    s.ok(&["paste", "--range", "--at", "6"]);
    s.export("b.mp4");
    s.assert_dur("b.mp4", 10.0, "base + copied range");
    s.assert_px("b.mp4", 6.5, RED, "pasted red head");
    s.assert_px("b.mp4", 8.5, GREEN, "pasted green tail");

    s.base();
    s.ok(&["delete", "--from-seg", "0", "--to-seg", "1"]);
    s.export("b.mp4");
    s.assert_dur("b.mp4", 2.0, "only blue remains");
    s.assert_px("b.mp4", 1.0, BLUE, "blue at the new start");
}

#[test]
fn a_range_lift_leaves_a_same_length_gap() {
    let s = Sandbox::new();
    s.base(); // red 0-2, green 2-4, blue 4-6
    s.ok(&["delete", "--from-seg", "0", "--to-seg", "1", "--lift"]);
    s.export("lift.mp4");
    s.assert_dur("lift.mp4", 6.0, "Lift keeps the length");
    s.assert_px("lift.mp4", 1.0, BLACK, "the lifted range is a gap");
    s.assert_px("lift.mp4", 4.5, BLUE, "blue did not slide");
    s.ok(&["undo"]);
    s.export("lift-undo.mp4");
    s.assert_px("lift-undo.mp4", 1.0, RED, "undo restores the lifted range");
    s.assert_px("lift-undo.mp4", 3.0, GREEN, "both segments are back");
}

#[test]
fn trim_in_ripples_trim_out_leaves_a_gap() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["trim-in", "--at", "1", "--ripple"]);
    s.export("b.mp4");
    s.assert_px("b.mp4", 0.5, RED, "red head pulled in");
    s.assert_dur("b.mp4", 5.0, "5 s");

    s.base();
    s.ok(&["trim-out", "--at", "1"]);
    s.export("b.mp4");
    s.assert_px("b.mp4", 0.5, RED, "red 0–1");
    s.assert_px("b.mp4", 1.5, BLACK, "the trimmed material is a gap");
    s.assert_dur("b.mp4", 6.0, "length preserved");
}

#[test]
fn a_trim_can_name_a_stable_clip_or_segment() {
    // red 0–2, green 2–4, blue 4–6. `--clip 2` names green while `--at 3`
    // names its new out edge; `--seg 1` names the same segment positionally.
    let s = Sandbox::new();
    s.base();
    s.ok(&["trim-out", "--clip", "2", "--at", "3"]);
    s.export("b.mp4");
    s.assert_px("b.mp4", 2.5, GREEN, "green 2–3");
    s.assert_px("b.mp4", 3.5, BLACK, "the trimmed tail is a gap");
    s.assert_dur("b.mp4", 6.0, "length preserved");

    s.base();
    s.ok(&["trim-in", "--seg", "1", "--at", "3", "--ripple"]);
    s.export("b.mp4");
    s.assert_px("b.mp4", 2.5, GREEN, "green 2–3");
    s.assert_px("b.mp4", 3.5, BLUE, "blue slid left");
    s.assert_dur("b.mp4", 5.0, "rippled shorter");

    // The edge must lie inside the named target; the refusal leaves the
    // project untouched.
    s.base();
    let err = s.err(&["trim-out", "--clip", "2", "--at", "1"]);
    assert!(err.contains("outside clip #2"), "{err}");
    s.export("b.mp4");
    s.assert_px("b.mp4", 3.0, GREEN, "green is untouched");
}

#[test]
fn gaps_insert_merge_delete() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["gap", "--at", "2", "--frames", "30"]);
    s.export("b.mp4");
    s.assert_px("b.mp4", 2.5, BLACK, "the inserted gap");
    s.assert_px("b.mp4", 4.0, GREEN, "green pushed to 3–5");
    s.assert_dur("b.mp4", 7.0, "7 s");

    // Count the row's `gap` token, not a substring: a checkout path can itself
    // contain "gap" (`test-review-gaps`), which every clip path repeats.
    let gap_rows = || {
        s.show()
            .lines()
            .filter(|line| line.split_whitespace().any(|word| word == "gap"))
            .count()
    };
    // Two adjacent gaps read as one row.
    s.base();
    s.ok(&["gap", "--at", "2", "--frames", "30"]);
    s.ok(&["gap", "--at", "3", "--frames", "30"]);
    assert_eq!(gap_rows(), 1, "adjacent gaps coalesced ({})", s.show());

    // An insert a frame either side of an existing gap's end snaps onto the
    // gap boundary and extends it: no adjacent second gap.
    for argv in [
        &["gap", "--at", "2.99", "--frames", "30"][..],
        &["gap", "--at", "3.01", "--frames", "30"][..],
    ] {
        s.base();
        s.ok(&["gap", "--at", "2", "--frames", "30"]);
        s.ok(argv);
        assert_eq!(gap_rows(), 1, "{argv:?} left one gap ({})", s.show());
    }

    // A gap pasted at the existing gap's snapped end extends it too.
    s.base();
    s.ok(&["gap", "--at", "2", "--frames", "30"]);
    s.ok(&["yank", "--at", "2.5"]);
    s.ok(&["paste", "--at", "2.99"]);
    assert_eq!(gap_rows(), 1, "the paste coalesced ({})", s.show());

    s.base();
    s.ok(&["gap", "--at", "2", "--frames", "30"]);
    s.ok(&["delete", "--at", "2.5"]);
    s.export("b.mp4");
    s.assert_px("b.mp4", 2.5, GREEN, "deleting the gap pulled green back");
    s.assert_dur("b.mp4", 6.0, "6 s");
}

#[test]
fn delete_keeps_the_length_the_tail_is_black() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["delete", "--clip", "2"]);
    s.export("b.mp4");
    s.assert_px("b.mp4", 3.0, BLACK, "green's span is a gap");
    s.assert_dur("b.mp4", 6.0, "length preserved");
}

// Deleting the middle clip leaves ids 1 and 3 with two segments. `--clip 3`
// must still find the surviving id, not `segments[3]` (out of bounds) or a
// renumbered index.
#[test]
fn a_clip_id_hole_is_addressed_by_id() {
    let s = Sandbox::new();
    s.base(); // ids 1, 2, 3
    s.ok(&["delete", "--clip", "2"]);
    let out = s.ok(&["effect", "eq", "--clip", "3", "--saturation", "0"]);
    assert!(out.contains("clip #3"), "{out}");
    let show = s.ok(&["show"]);
    assert!(show.contains("#3"), "{show}");
}

// Clip ids and segment indices are different spaces: the overlay clip is
// id 4 on track 2 *index 0*, deep in the ids but first in its track. Acting
// by `--clip` must find it by id — reading the number as a track, or as a
// 0-/1-based segment index on the base track, hits something else (or
// nothing) and leaves the wrong picture.
#[test]
fn clip_addresses_are_ids_not_indices() {
    let s = Sandbox::new();
    s.base(); // red 0–2 (id 1), green 2–4 (id 2), blue 4–6 (id 3)
    s.ok(&["track", "add", "video"]);
    s.ok(&["add", "blue.mp4", "--track", "2", "--in", "0", "--out", "2"]); // id 4, track 2 index 0
    s.ok(&["delete", "--clip", "4"]);
    s.export("b.mp4");
    s.assert_px("b.mp4", 0.5, RED, "the overlay blue is gone");
    s.assert_dur("b.mp4", 6.0, "the base track is untouched");

    // The same rule for effects: id 4 edits the overlay, not base index 4.
    s.base();
    s.ok(&["track", "add", "video"]);
    s.ok(&["add", "blue.mp4", "--track", "2", "--in", "0", "--out", "2"]);
    s.ok(&["effect", "eq", "--clip", "4", "--saturation", "0"]);
    s.export("g.mp4");
    let grey = s.px("g.mp4", 0.5);
    assert!(
        grey[0].abs_diff(grey[2]) < 8 && grey[1].abs_diff(grey[2]) < 8,
        "the overlay is desaturated, not the base: {grey:?}"
    );
    s.assert_px("g.mp4", 3.0, GREEN, "the base green is untouched");
}

/// Renumber asset ids to 101/102/103 and clip ids to 11/22/33 so no id equals
/// a 1-based position. Every id-addressed CLI verb must find the named clip
/// or asset, never an index, on this fixture.
#[test]
fn renumbered_ids_are_addressed_by_id_across_the_cli() {
    let s = Sandbox::new();
    s.base();
    let mut project: serde_json::Value =
        serde_json::from_str(&s.read(P)).expect("the base project");
    let asset_map = |old: u64| 100 + old;
    for (i, asset) in project["media"]
        .as_array_mut()
        .expect("media pool")
        .iter_mut()
        .enumerate()
    {
        asset["id"] = serde_json::json!(101 + i as u64);
    }
    for track in project["sequences"][0]["timeline"]["tracks"]
        .as_array_mut()
        .expect("tracks")
    {
        for segment in track["segments"].as_array_mut().expect("segments") {
            let Some(clip) = segment.get_mut("Clip") else {
                continue;
            };
            let old_id = clip["id"].as_u64().expect("clip id");
            clip["id"] = serde_json::json!(old_id * 11);
            let old_asset = clip["asset"].as_u64().expect("asset id");
            clip["asset"] = serde_json::json!(asset_map(old_asset));
        }
    }
    // Also carry non-positional group, annotation and sequence ids so their
    // verbs exercise the same id-vs-index rule.
    project["groups"] = serde_json::json!([{
        "id": 7,
        "name": "CAM 1",
        "parts": [{
            "asset": 101,
            "group_start": "0/1",
            "file_start": "0/1",
            "duration": "1/1"
        }]
    }]);
    project["annotations"] = serde_json::json!([{
        "id": 7,
        "sequence": 1,
        "kind": {"kind": "note", "text": "note"},
        "anchor": {"on": "source", "source": {"of": "asset", "id": 102}, "time": "0/1"},
        "provenance": {"actor": "Human", "at": 0}
    }]);
    let mut other = project["sequences"][0].clone();
    other["id"] = serde_json::json!(9);
    other["name"] = serde_json::json!("Other");
    project["sequences"]
        .as_array_mut()
        .expect("sequences")
        .push(other);
    let fixture = serde_json::to_string_pretty(&project).expect("json");
    let reset = |s: &Sandbox| s.write(P, &fixture);
    let segments = |s: &Sandbox| -> Vec<serde_json::Value> {
        let project: serde_json::Value =
            serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
        project["sequences"][0]["timeline"]["tracks"][0]["segments"]
            .as_array()
            .expect("segments")
            .clone()
    };
    let clip = |segs: &[serde_json::Value], id: u64| -> Option<serde_json::Value> {
        segs.iter()
            .find(|segment| segment["Clip"]["id"] == id)
            .map(|segment| segment["Clip"].clone())
    };

    // delete and remove --clip address the renumbered id.
    for argv in [&["delete", "--clip", "22"][..], &["remove", "22"][..]] {
        reset(&s);
        s.ok(argv);
        let segs = segments(&s);
        let ids: Vec<u64> = segs
            .iter()
            .filter_map(|segment| segment["Clip"]["id"].as_u64())
            .collect();
        assert!(!ids.contains(&22), "{argv:?} left clip #22: {segs:?}");
        assert!(ids.contains(&11) && ids.contains(&33), "{argv:?}: {segs:?}");
    }

    // Effect add/remove/clear act on clip #22 only.
    reset(&s);
    s.ok(&["effect", "eq", "--clip", "22", "--saturation", "0"]);
    let segs = segments(&s);
    assert_eq!(
        clip(&segs, 22).unwrap()["effects"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(
        clip(&segs, 11).unwrap()["effects"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    s.ok(&["effect", "rm", "--clip", "22", "--index", "0"]);
    assert!(
        clip(&segments(&s), 22).unwrap()["effects"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    s.ok(&["effect", "eq", "--clip", "22", "--saturation", "0"]);
    s.ok(&["effect", "clear", "--clip", "22"]);
    let segs = segments(&s);
    assert!(
        clip(&segs, 22).unwrap()["effects"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(
        clip(&segs, 33).unwrap()["effects"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    // Speed and trims by --clip.
    reset(&s);
    s.ok(&["speed", "22", "200"]);
    let segs = segments(&s);
    assert_eq!(clip(&segs, 22).unwrap()["speed"], "2/1");
    assert_eq!(clip(&segs, 11).unwrap()["speed"], "1/1");

    reset(&s);
    s.ok(&["trim-in", "--clip", "22", "--at", "2.5"]);
    let segs = segments(&s);
    assert_eq!(clip(&segs, 22).unwrap()["asset_in"], "1/2");
    assert_eq!(clip(&segs, 11).unwrap()["asset_in"], "0/1");

    reset(&s);
    s.ok(&["trim-out", "--clip", "22", "--at", "3.5"]);
    let segs = segments(&s);
    assert_eq!(clip(&segs, 22).unwrap()["asset_out"], "3/2");

    // Extend the last clip by id (it has no follower to absorb).
    reset(&s);
    s.ok(&["extend", "--clip", "33", "--edge", "out", "--to", "7"]);
    let segs = segments(&s);
    assert_eq!(clip(&segs, 33).unwrap()["asset_out"], "3/1");

    // Yank by id pastes the green source, not a positional neighbour.
    reset(&s);
    s.ok(&["yank", "--clip", "22"]);
    s.ok(&["paste", "--at", "6"]);
    let segs = segments(&s);
    let pasted = segs
        .last()
        .and_then(|segment| segment.get("Clip"))
        .expect("pasted clip");
    assert_eq!(pasted["asset"], 102);
    assert_eq!(pasted["asset_in"], "0/1");
    assert_eq!(pasted["asset_out"], "2/1");

    // `frames --clip` and `frames --asset` both resolve the renumbered ids.
    reset(&s);
    let clip_out = s.file("by-clip-frames");
    let manifest = s.ok(&[
        "frames",
        "--clip",
        "22",
        "--fps",
        "5",
        "--width",
        "8",
        "--height",
        "6",
        "--out",
        clip_out.to_str().expect("UTF-8 path"),
    ]);
    assert!(
        std::path::Path::new(manifest.trim()).is_file(),
        "{manifest}"
    );
    let asset_out = s.file("by-asset-frames");
    let manifest = s.ok(&[
        "frames",
        "--asset",
        "102",
        "--duration",
        "1",
        "--fps",
        "5",
        "--width",
        "8",
        "--height",
        "6",
        "--out",
        asset_out.to_str().expect("UTF-8 path"),
    ]);
    assert!(
        std::path::Path::new(manifest.trim()).is_file(),
        "{manifest}"
    );

    // A source annotation resolves the renumbered asset id.
    reset(&s);
    s.ok(&["annotation", "add", "hi", "--asset", "102", "--time", "0"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(
        project["annotations"][1]["anchor"]["source"]["id"], 102,
        "the source note names asset #102"
    );

    // Non-positional annotation, group and sequence ids are addressed by id.
    reset(&s);
    s.ok(&["annotation", "retitle", "7", "changed"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(project["annotations"][0]["kind"]["text"], "changed");

    reset(&s);
    s.ok(&["annotation", "resolve", "7"]);
    assert!(
        s.ok(&["annotation", "ls"]).contains("[resolved]"),
        "resolve addressed annotation #7"
    );

    reset(&s);
    s.ok(&["annotation", "rm", "7"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert!(project["annotations"].as_array().unwrap().is_empty());

    reset(&s);
    s.ok(&["group", "rm", "7"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert!(project["groups"].as_array().unwrap().is_empty());

    reset(&s);
    s.ok(&["sequence", "use", "9"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(project["active"], 9);

    reset(&s);
    // Drop the copied sequence so asset #103 is unused once the blue clip is
    // removed from the active sequence too.
    let mut single: serde_json::Value = serde_json::from_str(&fixture).expect("fixture JSON");
    single["sequences"].as_array_mut().unwrap().truncate(1);
    s.write(P, &serde_json::to_string_pretty(&single).expect("json"));
    s.ok(&["delete", "--clip", "33"]);
    s.ok(&["media", "rm", "103"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let asset_ids: Vec<u64> = project["media"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|asset| asset["id"].as_u64())
        .collect();
    assert!(
        !asset_ids.contains(&103),
        "media rm removed asset #103: {asset_ids:?}"
    );

    // `analysis import --asset` resolves the renumbered pooled asset.
    reset(&s);
    s.write(
        "take.json",
        r#"{"words":[{"text":"hello","start":"0/1","end":"1/1"}]}"#,
    );
    let hash = s
        .ok(&["analysis", "import", "--asset", "102", "take.json"])
        .trim()
        .to_string();
    assert!(hash.starts_with("t1-"), "{hash}");
}

#[test]
fn paste_over_vs_ripple() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["yank", "--clip", "1"]);
    s.ok(&["paste", "--at", "1"]);
    let show = s.show();
    assert!(
        show.contains("1 – 3"),
        "the paste covers exactly 1–3:\n{show}"
    );
    assert!(
        show.contains("(src 1–2)"),
        "the covered green was trimmed to its tail:\n{show}"
    );
    s.export("b.mp4");
    s.assert_px("b.mp4", 2.0, RED, "the pasted red");
    s.assert_dur("b.mp4", 6.0, "length unchanged");

    s.base();
    s.ok(&["yank", "--clip", "1"]);
    s.ok(&["paste", "--at", "0", "--ripple"]);
    s.export("b.mp4");
    s.assert_px("b.mp4", 1.0, RED, "the ripple paste sits first");
    s.assert_px("b.mp4", 3.0, RED, "the original red follows");
    s.assert_dur("b.mp4", 8.0, "8 s");
}

#[test]
fn a_yanked_transition_cannot_be_pasted_on_its_own() {
    let s = Sandbox::new();
    s.base(); // red 0–2, green 2–4, blue 4–6
    s.ok(&["transition", "--at", "2", "--frames", "15"]);
    // The playhead inside the blend addresses the transition, not a clip.
    s.ok(&["yank", "--at", "1.9"]);
    for extra in [&[][..], &["--ripple"][..]] {
        let mut argv = vec!["paste", "--at", "0"];
        argv.extend_from_slice(extra);
        let err = s.err(&argv);
        assert!(
            err.contains("a transition can't be pasted on its own"),
            "{argv:?}: {err}"
        );
    }
    // Both refusals left the sequence exactly as it was.
    assert!(s.show().contains("15f"), "{}", s.show());
}

#[test]
fn a_head_extended_keyed_crop_saves_a_negative_origin() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0.5", "--out", "2.5"]);
    s.ok(&["effect", "crop", "--clip", "1", "--x", "0", "--w", "50"]);
    s.ok(&[
        "effect", "crop", "--clip", "1", "--at", "1", "--x", "20", "--w", "50",
    ]);
    // Reveal 0.5 s before the authored head. The next command reloads the
    // saved project, so this also exercises the signed origin serializer.
    s.ok(&["extend", "--clip", "1", "--edge", "in", "--to", "-0.5"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let crop = &project["sequences"][0]["timeline"]["tracks"][0]["segments"][0]["Clip"]["effects"]
        [0]["Crop"];
    assert_eq!(
        crop["origin"], "-1/2",
        "the head extension persists a signed origin: {crop}"
    );
    s.export("negative-origin.mp4");
    s.assert_dur("negative-origin.mp4", 2.5, "0.5 s head + 2 s clip");
}

#[test]
fn speed_source_timeline_math() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "4"]);
    s.ok(&["speed", "1", "200"]);
    s.ok(&["trim-in", "--at", "1"]);
    let show = s.show();
    assert!(
        show.contains("(src 2–4)"),
        "1 timeline s at 2× consumes 2 source s:\n{show}"
    );
    s.ok(&["extend", "--clip", "1", "--edge", "out", "--to", "2.5"]);
    let show = s.show();
    assert!(
        show.contains("(src 2–5)"),
        "0.5 timeline s at 2× adds 1 source s:\n{show}"
    );
    s.export("s.mp4");
    s.assert_dur("s.mp4", 2.5, "2.5 s");
    let report = s.export_report("s2.mp4");
    assert!(report.contains("75 frames"), "30 fps × 2.5 s:\n{report}");
}

/// The probe's 1 s visible clip + 1 s blend at 200%: the blend shrinks to one
/// frame, the neighbour reclaims the material, and the export loses only that
/// frame — never the clip's whole span.
#[test]
fn speed_shrinks_a_blend_to_keep_the_export_length() {
    let s = Sandbox::new();
    s.base(); // red 0-2, green 2-4, blue 4-6
    s.ok(&["transition", "dissolve", "--at", "2", "--frames", "30"]);
    // red' 0-1 · blend 1-2 · green' 2-3 · blue 3-5
    s.ok(&["speed", "1", "200"]);
    let show = s.show();
    assert!(
        show.contains("(1f)"),
        "the blend shrank to one frame:\n{show}"
    );
    let report = s.export_report("blend-speed.mp4");
    assert!(
        report.contains("149 frames"),
        "5 s minus the freed frame at 30 fps:\n{report}"
    );
    s.assert_dur("blend-speed.mp4", 149.0 / 30.0, "149 frames");
    s.assert_px("blend-speed.mp4", 0.5, RED, "the retimed clip is visible");
    s.assert_px("blend-speed.mp4", 1.5, GREEN, "green follows the blend");
    s.assert_px("blend-speed.mp4", 3.5, BLUE, "blue stays put");
}

#[test]
fn audio_retiming_keeps_the_audio() {
    let s = Sandbox::new();
    for (rate, want) in [("200", 1.0), ("50", 4.0), ("40", 5.0), ("300", 0.666667)] {
        s.ok(&["init", "--force"]);
        s.ok(&["import", "red.mp4"]);
        s.ok(&["add", "red.mp4", "--in", "0", "--out", "2"]);
        s.ok(&["speed", "1", rate]);
        s.export("r.mp4");
        s.assert_dur("r.mp4", want, &format!("a 2 s clip at {rate}%"));
        assert!(s.has_audio("r.mp4"), "{rate}% keeps its audio");
    }
}

/// A fade may cover a clip's whole visible span: the clip segment disappears
/// into a transition-only span, `show`/`edl` still describe it, and the
/// export keeps the timeline length with a real fade at both edges.
#[test]
fn a_full_clip_fade_exports_and_shows_as_a_transition() {
    let s = Sandbox::new();
    s.base(); // red 0-2, green 2-4, blue 4-6
    s.ok(&["delete", "--clip", "2"]); // red, gap 2-4, blue
    s.ok(&["transition", "fade", "--at", "2", "--frames", "60"]);

    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let segments = project["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .expect("segments");
    assert!(
        segments[0].get("Transition").is_some(),
        "the whole red clip is a transition-only span: {segments:?}"
    );
    assert!(
        !segments
            .iter()
            .any(|s| s.get("Clip").is_some_and(|c| c["id"] == 1)),
        "clip-id addressing for the span is gone"
    );
    let show = s.ok(&["show"]);
    assert!(show.contains("transition #"), "{show}");

    // The monitor's composite EDL and the export both understand the span.
    let edl = s.ok(&["edl"]);
    assert!(edl.starts_with("edl://"), "{edl}");
    s.export("tail-fade.mp4");
    s.assert_dur("tail-fade.mp4", 6.0, "a full fade keeps the length");
    s.assert_px_ne("tail-fade.mp4", 0.1, BLACK, "the fade starts on the clip");
    s.assert_px("tail-fade.mp4", 1.9, BLACK, "and ends on black");
    s.assert_px("tail-fade.mp4", 5.0, BLUE, "the follower is untouched");

    // The mirror at the head: a gap fades into the whole blue clip.
    s.ok(&["undo"]);
    s.ok(&["transition", "fade", "--at", "4", "--frames", "60"]);
    s.export("head-fade.mp4");
    s.assert_dur("head-fade.mp4", 6.0, "a head fade keeps the length");
    s.assert_px("head-fade.mp4", 0.1, RED, "red is untouched before the gap");
    s.assert_px("head-fade.mp4", 4.1, BLACK, "the head fade starts black");
    s.assert_px_ne("head-fade.mp4", 5.9, BLACK, "and lands on the clip");

    // Undo restores the clip and its place as a clip segment.
    s.ok(&["undo"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let segments = project["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .expect("segments");
    assert!(
        segments
            .iter()
            .any(|s| s.get("Clip").is_some_and(|c| c["id"] == 3)),
        "undo brings the whole blue clip back: {segments:?}"
    );
}

#[test]
fn split_all_cuts_every_track_in_one_step() {
    let s = Sandbox::new();
    s.local_base(); // red 0–2, green 2–4, blue 4–6
    s.ok(&["track", "add", "audio"]);
    s.ok(&[
        "add", "red.mp4", "--track", "2", "--at", "0", "--in", "0", "--out", "2",
    ]);
    s.ok(&["split-all", "--at", "1"]);
    let show = |s: &Sandbox| -> serde_json::Value {
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json")
    };
    let after = show(&s);
    assert_eq!(
        after["sequences"][0]["timeline"]["tracks"][0]["segments"]
            .as_array()
            .expect("video segments")
            .len(),
        4,
        "red split into two, plus green and blue"
    );
    assert_eq!(
        after["sequences"][0]["timeline"]["tracks"][1]["segments"]
            .as_array()
            .expect("audio segments")
            .len(),
        2,
        "the audio clip split too"
    );
    s.ok(&["undo"]);
    let undone = show(&s);
    assert_eq!(
        undone["sequences"][0]["timeline"]["tracks"][0]["segments"]
            .as_array()
            .expect("video segments")
            .len(),
        3,
        "one undo restores the video track"
    );
    assert_eq!(
        undone["sequences"][0]["timeline"]["tracks"][1]["segments"]
            .as_array()
            .expect("audio segments")
            .len(),
        1,
        "and the audio track"
    );
}

/// A full-clip fade replaces the clip segment with a transition-only span
/// that keeps the consumed id: a clip-relative note still resolves, and
/// effect edits addressed by that id reach the fade side. Undo restores the
/// clip and its place as a clip segment. A sequence marker has no clip to lose.
#[test]
fn a_full_fade_keeps_a_clip_relative_note_and_undo_restores_the_clip() {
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
    assert!(!message.contains("dropped annotation"), "{message}");
    let listing = s.ok(&["annotation", "ls"]);
    assert!(
        listing.contains("pin"),
        "the clip-relative note survives the fade: {listing}"
    );
    assert!(
        listing.contains("keep"),
        "the sequence marker survives: {listing}"
    );

    // The consumed id still addresses the fade side for an effect edit.
    s.ok(&["effect", "eq", "--clip", "1", "--brightness", "0.2"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let segments = project["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .expect("segments");
    assert!(
        segments[0]
            .get("Transition")
            .and_then(|t| t["a"]["Clip"].get("owner"))
            .is_some_and(|id| id == 1),
        "the transition side owns the consumed clip id: {segments:?}"
    );

    s.ok(&["undo"]);
    s.ok(&["undo"]);
    let listing = s.ok(&["annotation", "ls"]);
    assert!(
        listing.contains("pin"),
        "both undos keep the note: {listing}"
    );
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

#[test]
fn adding_a_clip_at_a_fade_far_edge_reanchors_or_refuses() {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&[
        "add", "red.mp4", "--track", "1", "--at", "0", "--in", "0", "--out", "2",
    ]);
    s.ok(&[
        "transition",
        "fade",
        "--track",
        "1",
        "--at",
        "2",
        "--frames",
        "30",
    ]);
    let project = |s: &Sandbox| -> serde_json::Value {
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json")
    };
    let before = project(&s);
    let segments = before["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .expect("segments");
    assert_eq!(segments.len(), 2, "{segments:?}");
    assert!(segments[1].get("Transition").is_some(), "{segments:?}");

    // A clip with a 1 s pre-roll supplies the fade's new b side.
    s.ok(&[
        "add",
        "green.mp4",
        "--track",
        "1",
        "--at",
        "2",
        "--in",
        "1",
        "--out",
        "2",
    ]);
    let p = project(&s);
    let segments = p["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .expect("segments");
    assert_eq!(segments.len(), 3, "{segments:?}");
    assert_eq!(segments[1]["Transition"]["dur"], "1/1");
    assert_eq!(segments[2]["Clip"]["asset_in"], "1/1");
    s.export("fade-tail-insert.mp4");
    s.assert_dur("fade-tail-insert.mp4", 3.0, "the fade plus new clip");
    s.assert_px("fade-tail-insert.mp4", 0.5, RED, "early red");
    s.assert_px("fade-tail-insert.mp4", 2.5, GREEN, "late green");

    // A clip without pre-roll refuses with a typed error, not an invariant panic.
    s.ok(&["undo"]);
    let before = project(&s);
    let err = s.err(&[
        "add",
        "green.mp4",
        "--track",
        "1",
        "--at",
        "2",
        "--in",
        "0",
        "--out",
        "1",
    ]);
    assert!(err.contains("material before its in-point"), "{err}");
    assert_eq!(
        project(&s),
        before,
        "refused add leaves the project unchanged"
    );
}
