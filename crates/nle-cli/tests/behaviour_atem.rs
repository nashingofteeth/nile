//! Behaviour: ATEM switcher-log import (parts, source groups, manifest/audio).

mod common;

use std::fs;

use common::*;

const ATEM_LOG: &str = include_str!("../../../fixtures/atem.jsonl");

fn atem_media(s: &Sandbox) {
    for (from, to) in [
        ("red.mp4", "cam_a.mp4"),
        ("green.mp4", "cam_b.mp4"),
        ("red.mp4", "cam_a_02.mp4"),
        ("green.mp4", "cam_b_02.mp4"),
    ] {
        fs::copy(s.file(from), s.file(to)).expect("copy ATEM media");
    }
}

#[test]
fn import_atem_builds_parts_groups_and_cuts() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write("show.jsonl", ATEM_LOG);
    s.ok(&["import-atem", "show.jsonl", "--media", ".", "--fps", "30"]);

    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let sequence = &project["sequences"][0];
    assert_eq!(sequence["fps"], "30/1");
    let clips: Vec<&serde_json::Value> = sequence["timeline"]["tracks"][0]["segments"]
        .as_array()
        .expect("segments")
        .iter()
        .collect();
    assert_eq!(clips.len(), 4, "two parts, two cuts each");
    // The part-local source in-points: 0–2, 2–4, then 0–2, 2–3.
    let spans: Vec<(&str, &str)> = clips
        .iter()
        .map(|s| {
            let clip = &s["Clip"];
            (
                clip["asset_in"].as_str().expect("in"),
                clip["asset_out"].as_str().expect("out"),
            )
        })
        .collect();
    assert_eq!(
        spans,
        vec![
            ("0/1", "2/1"),
            ("2/1", "4/1"),
            ("0/1", "2/1"),
            ("2/1", "3/1")
        ]
    );

    let groups = project["groups"].as_array().expect("groups");
    assert_eq!(groups.len(), 2, "one group per camera");
    let names: Vec<&str> = groups.iter().map(|g| g["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["CAM 1", "CAM 2"]);
    let cam1 = groups[0]["parts"].as_array().unwrap();
    assert_eq!(cam1.len(), 2);
    assert_eq!(cam1[0]["group_start"], "0/1");
    assert_eq!(cam1[0]["file_start"], "0/1");
    assert_eq!(cam1[0]["duration"], "2/1");
    assert_eq!(cam1[1]["group_start"], "4/1");
    assert_eq!(cam1[1]["file_start"], "0/1");
    assert_eq!(cam1[1]["duration"], "2/1");
    assert_eq!(groups[1]["parts"].as_array().unwrap().len(), 2);

    s.ok(&["export", "-o", "atem.mp4"]);
    assert_eq!(s.frame_count("atem.mp4"), 210, "7 s at 30 fps");
}

#[test]
fn import_atem_appends_and_refuses_a_bad_log() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write("show.jsonl", ATEM_LOG);
    s.ok(&["import-atem", "show.jsonl", "--media", ".", "--fps", "30"]);
    s.ok(&["import-atem", "show.jsonl", "--media", ".", "--append"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let clips = project["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(
        clips, 8,
        "append adds the same four cuts after the first pass"
    );

    let s = Sandbox::new();
    s.write("bad.jsonl", "not a log\n");
    let out = s.run(&["import-atem", "bad.jsonl", "--media", ".", "--fps", "30"]);
    let text = merged(&out);
    assert!(!out.status.success(), "{text}");
    assert!(!s.file(P).exists(), "no project was written");
}

#[test]
fn import_atem_places_audio_and_reads_a_manifest() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write("show.jsonl", ATEM_LOG);
    s.ok(&[
        "import-atem",
        "show.jsonl",
        "--media",
        ".",
        "--fps",
        "30",
        "--audio",
        "audio_only.m4a",
    ]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .expect("tracks");
    assert_eq!(tracks.len(), 2, "audio lands on a new track");
    assert_eq!(tracks[1]["kind"], "Audio");
    let audio = &tracks[1]["segments"][0]["Clip"];
    assert_eq!(audio["asset_in"], "0/1");
    assert_eq!(
        audio["asset_out"], "2/1",
        "the 2 s mic is clamped to its length"
    );

    // No --fps: the manifest supplies the grid. The log names a missing file;
    // the manifest's ISO supplies the real one.
    let s = Sandbox::new();
    atem_media(&s);
    s.write(
        "show.jsonl",
        "{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"missing_a.mp4\",\"startTimecode\":\"00:00:00:00\"},{\"_index_\":1,\"name\":\"Camera 2\",\"file\":\"missing_b.mp4\",\"startTimecode\":\"00:00:00:00\"}]}\n\
         {\"masterTimecode\":\"00:00:04:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":false}]}\n",
    );
    fs::create_dir_all(s.path().join(".clipgen")).unwrap();
    s.write(
        ".clipgen/manifest.json",
        r#"{"timelineFps":30,"isos":[{"cam":1,"part":1,"file":"cam_a.mp4","duration":4}]}"#,
    );
    s.ok(&["import-atem", "show.jsonl", "--media", "."]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(project["sequences"][0]["fps"], "30/1");
}

#[test]
fn import_atem_maps_a_dve_key_to_a_keyed_overlay_track() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write(
        "show.jsonl",
        "{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true,\"upstreamKeys\":[{\"keyType\":\"Luma\",\"onAir\":false,\"fillSource\":12,\"xSizePercent\":1.5,\"ySizePercent\":1.5,\"xPosPercent\":0.0,\"yPosPercent\":0.0,\"_index_\":0}]}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"cam_a.mp4\",\"startTimecode\":\"00:00:00:00\"},{\"_index_\":1,\"name\":\"Camera 2\",\"file\":\"cam_b.mp4\",\"startTimecode\":\"00:00:00:00\"}]}\n\
         {\"masterTimecode\":\"00:00:00:12\",\"mixEffectBlocks\":[{\"upstreamKeys\":[{\"keyType\":\"DVE\",\"fillSource\":1,\"_index_\":0}]}]}\n\
         {\"masterTimecode\":\"00:00:01:00\",\"mixEffectBlocks\":[{\"upstreamKeys\":[{\"onAir\":true,\"_index_\":0}]}]}\n\
         {\"masterTimecode\":\"00:00:02:00\",\"mixEffectBlocks\":[{\"upstreamKeys\":[{\"xPosPercent\":-4.0,\"_index_\":0}]}]}\n\
         {\"masterTimecode\":\"00:00:03:00\",\"mixEffectBlocks\":[{\"upstreamKeys\":[{\"onAir\":false,\"_index_\":0}],\"onAir\":false}]}\n",
    );
    s.ok(&["import-atem", "show.jsonl", "--media", ".", "--fps", "30"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .unwrap();
    assert_eq!(tracks.len(), 2, "program + overlay");
    assert_eq!(tracks[1]["kind"], "Video");
    let overlay = tracks[1]["segments"].as_array().unwrap();
    assert_eq!(overlay.len(), 2, "leading gap + on-air clip: {overlay:?}");
    assert_eq!(overlay[0]["Gap"]["duration"], "1/1");
    let clip = &overlay[1]["Clip"];
    assert_eq!(clip["asset_in"], "1/1");
    assert_eq!(clip["asset_out"], "3/1");
    let effects = clip["effects"].as_array().unwrap();
    assert_eq!(effects.len(), 2);
    let offset = &effects[0]["Offset"];
    assert_eq!(
        (offset["x"].as_f64(), offset["y"].as_f64()),
        (Some(0.0), Some(0.0))
    );
    let scale = &effects[1]["Scale"];
    assert_eq!(
        (scale["w"].as_f64(), scale["h"].as_f64()),
        (Some(150.0), Some(150.0))
    );
    assert_eq!(scale.get("keys"), None, "constant scale stays static");
    let keys = offset["keys"].as_array().unwrap();
    assert_eq!(keys.len(), 2, "hold frame 29 then step on frame 30");
    assert_eq!(keys[0]["at"], "29/30");
    assert_eq!(keys[0]["x"], 0.0);
    assert_eq!(keys[1]["at"], "1/1");
    assert_eq!(keys[1]["x"], -10.0);
    s.ok(&["export", "-o", "dve.mp4"]);
    assert_eq!(s.frame_count("dve.mp4"), 90);
}

#[test]
fn import_atem_same_frame_dve_updates_and_open_tail_extension() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write(
        "show.jsonl",
        "{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true,\"upstreamKeys\":[{\"keyType\":\"Luma\",\"onAir\":false,\"fillSource\":12,\"xSizePercent\":1.5,\"ySizePercent\":1.5,\"xPosPercent\":0.0,\"yPosPercent\":0.0,\"_index_\":0}]}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"cam_a.mp4\",\"startTimecode\":\"00:00:00:00\"},{\"_index_\":1,\"name\":\"Camera 2\",\"file\":\"cam_b.mp4\",\"startTimecode\":\"00:00:00:00\"}]}\n\
         {\"masterTimecode\":\"00:00:00:12\",\"mixEffectBlocks\":[{\"upstreamKeys\":[{\"keyType\":\"DVE\",\"fillSource\":1,\"_index_\":0}]}]}\n\
         {\"masterTimecode\":\"00:00:01:00\",\"mixEffectBlocks\":[{\"upstreamKeys\":[{\"onAir\":true,\"_index_\":0}]}]}\n\
         {\"masterTimecode\":\"00:00:01:00\",\"mixEffectBlocks\":[{\"upstreamKeys\":[{\"xPosPercent\":-8.0,\"_index_\":0}]}]}\n",
    );
    s.ok(&["import-atem", "show.jsonl", "--media", ".", "--fps", "30"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .unwrap();
    let program = &tracks[0]["segments"].as_array().unwrap()[0]["Clip"];
    let overlay = tracks[1]["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|segment| segment.get("Clip"))
        .expect("overlay clip");
    assert_eq!(
        overlay["asset_out"], program["asset_out"],
        "open-tail DVE extends to the program tail"
    );
    let offset = &overlay["effects"][0]["Offset"];
    assert_eq!(offset["x"], -20.0, "same-frame pan reached the clip base");
    assert_eq!(offset.get("keys"), None, "no duplicate-frame keyframe");
}

#[test]
fn import_atem_falls_back_to_the_part_length_without_off_air() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write(
        "show.jsonl",
        "{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"cam_a.mp4\",\"startTimecode\":\"00:00:00:00\"},{\"_index_\":1,\"name\":\"Camera 2\",\"file\":\"cam_b.mp4\",\"startTimecode\":\"00:00:00:00\"}]}\n\
         {\"masterTimecode\":\"00:00:01:00\",\"mixEffectBlocks\":[{\"source\":1,\"onAir\":true}]}\n",
    );
    s.ok(&["import-atem", "show.jsonl", "--media", ".", "--fps", "30"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let clips = project["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .unwrap();
    assert_eq!(clips.len(), 2);
    let last = &clips[1]["Clip"];
    assert_eq!(last["asset_in"], "1/1");
    assert_eq!(
        last["asset_out"], "5/1",
        "the 5 s camera tail closes the part"
    );
    s.ok(&["export", "-o", "fallback.mp4"]);
    assert_eq!(
        s.frame_count("fallback.mp4"),
        150,
        "the part is 5 s at 30 fps"
    );
}

#[test]
fn import_atem_keeps_a_group_when_a_camera_cuts_back() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write(
        "show.jsonl",
        "{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"cam_a.mp4\",\"startTimecode\":\"00:00:00:00\"},{\"_index_\":1,\"name\":\"Camera 2\",\"file\":\"cam_b.mp4\",\"startTimecode\":\"00:00:00:00\"}]}\n\
         {\"masterTimecode\":\"00:00:01:00\",\"mixEffectBlocks\":[{\"source\":1,\"onAir\":true}]}\n\
         {\"masterTimecode\":\"00:00:02:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}]}\n\
         {\"masterTimecode\":\"00:00:03:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":false}]}\n",
    );
    s.ok(&["import-atem", "show.jsonl", "--media", ".", "--fps", "30"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let groups = project["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0]["name"], "CAM 1");
    assert_eq!(groups[0]["parts"].as_array().unwrap().len(), 2);
}

#[test]
fn import_atem_manifest_iso_uses_the_session_part() {
    let s = Sandbox::new();
    s.write(
        "show.jsonl",
        "{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"missing_one.mp4\",\"startTimecode\":\"00:00:00:00\"}]}\n\
         {\"masterTimecode\":\"00:00:02:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":false}]}\n\
         {\"version\":1,\"masterTimecode\":\"00:00:04:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"missing_two.mp4\",\"startTimecode\":\"00:00:04:00\"}]}\n\
         {\"masterTimecode\":\"00:00:06:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":false}]}\n",
    );
    s.write(
        "manifest.json",
        r#"{"timelineFps":30,"isos":[{"cam":1,"part":1,"file":"red.mp4","duration":2},{"cam":1,"part":2,"file":"blue.mp4","duration":2}]}"#,
    );
    s.ok(&[
        "import-atem",
        "show.jsonl",
        "--manifest",
        "manifest.json",
        "--media",
        ".",
    ]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let media = project["media"].as_array().unwrap();
    let clips = project["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .unwrap();
    for (i, want) in ["red.mp4", "blue.mp4"].iter().enumerate() {
        let asset = clips[i]["Clip"]["asset"].as_u64().unwrap() as usize;
        assert!(
            media[asset - 1]["path"].as_str().unwrap().ends_with(want),
            "part {} resolved to {}",
            i + 1,
            media[asset - 1]["path"]
        );
    }
}

#[test]
fn import_atem_manifest_duration_closes_a_tail_without_off_air() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write(
        "show.jsonl",
        "{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"missing.mp4\",\"startTimecode\":\"00:00:00:00\"}]}\n",
    );
    s.write(
        "manifest.json",
        r#"{"timelineFps":30,"isos":[{"cam":1,"part":1,"file":"cam_a.mp4","duration":3}]}"#,
    );
    s.ok(&[
        "import-atem",
        "show.jsonl",
        "--manifest",
        "manifest.json",
        "--media",
        ".",
    ]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let clip = &project["sequences"][0]["timeline"]["tracks"][0]["segments"][0]["Clip"];
    assert_eq!(clip["asset_in"], "0/1");
    assert_eq!(
        clip["asset_out"], "3/1",
        "the manifest part length closes the tail"
    );
}

#[test]
fn import_atem_resolves_a_relative_manifest_iso_beside_the_log() {
    let s = Sandbox::new();
    fs::create_dir_all(s.path().join("show/.clipgen")).unwrap();
    fs::copy(s.file("red.mp4"), s.path().join("show/cam_a.mp4")).unwrap();
    s.write(
        "show/show.jsonl",
        "{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"missing.mp4\",\"startTimecode\":\"00:00:00:00\"}]}\n",
    );
    s.write(
        "show/.clipgen/manifest.json",
        r#"{"timelineFps":30,"isos":[{"cam":1,"part":1,"file":"cam_a.mp4","duration":2}]}"#,
    );
    s.ok(&["import-atem", "show/show.jsonl"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert!(
        project["media"][0]["path"]
            .as_str()
            .unwrap()
            .ends_with("show/cam_a.mp4")
    );
}

#[test]
fn import_atem_fallback_ends_at_the_session_start_plus_the_part_length() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write(
        "show.jsonl",
        "{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"cam_a.mp4\",\"startTimecode\":\"00:00:00:00\"},{\"_index_\":1,\"name\":\"Camera 2\",\"file\":\"cam_b.mp4\",\"startTimecode\":\"00:00:00:00\"}]}\n\
         {\"masterTimecode\":\"00:00:01:00\",\"mixEffectBlocks\":[{\"source\":1,\"onAir\":true}]}\n",
    );
    s.write(
        "manifest.json",
        r#"{"timelineFps":30,"isos":[{"cam":1,"part":1,"file":"cam_a.mp4","duration":2}]}"#,
    );
    s.ok(&[
        "import-atem",
        "show.jsonl",
        "--manifest",
        "manifest.json",
        "--media",
        ".",
    ]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let clips = project["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .unwrap();
    assert_eq!(clips.len(), 2);
    assert_eq!(clips[1]["Clip"]["asset_in"], "1/1");
    assert_eq!(
        clips[1]["Clip"]["asset_out"], "2/1",
        "the 2 s manifest part ends the tail at session_start+2 s, not cut_start+2 s"
    );
    assert_eq!(project["groups"].as_array().unwrap().len(), 2);
}

#[test]
fn import_atem_resolves_a_relative_iso_beside_an_explicit_manifest() {
    let s = Sandbox::new();
    fs::create_dir_all(s.path().join("logs")).unwrap();
    fs::create_dir_all(s.path().join("manifest")).unwrap();
    fs::copy(s.file("red.mp4"), s.path().join("manifest/cam_a.mp4")).unwrap();
    s.write(
        "logs/show.jsonl",
        "{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"missing.mp4\",\"startTimecode\":\"00:00:00:00\"}]}\n",
    );
    s.write(
        "manifest/m.json",
        r#"{"timelineFps":30,"isos":[{"cam":1,"part":1,"file":"cam_a.mp4","duration":2}]}"#,
    );
    s.ok(&[
        "import-atem",
        "logs/show.jsonl",
        "--manifest",
        "manifest/m.json",
    ]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert!(
        project["media"][0]["path"]
            .as_str()
            .unwrap()
            .ends_with("manifest/cam_a.mp4")
    );
}

#[test]
fn import_atem_refuses_an_overflowing_manifest_tail_without_panicking() {
    for (duration, label) in [
        ("1e19", "numeric overflow"),
        (r#""1e400""#, "string exponent overflow"),
        (r#""inf""#, "infinite string"),
        (r#""NaN""#, "NaN string"),
        ("-5", "negative number"),
    ] {
        let s = Sandbox::new();
        atem_media(&s);
        s.write(
            "show.jsonl",
            "{\"version\":1,\"masterTimecode\":\"01:00:00:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"cam_a.mp4\",\"startTimecode\":\"00:00:00:00\"}]}\n",
        );
        s.write(
            "manifest.json",
            &format!(
                r#"{{"timelineFps":30,"isos":[{{"cam":1,"part":1,"file":"cam_a.mp4","duration":{duration}}}]}}"#
            ),
        );
        let out = s.run(&[
            "import-atem",
            "show.jsonl",
            "--manifest",
            "manifest.json",
            "--media",
            ".",
        ]);
        let text = merged(&out);
        assert!(!out.status.success(), "{label}: {text}");
        assert!(
            !text.contains("panicked"),
            "{label}: typed refusal, not a panic: {text}"
        );
        assert!(!s.file(P).exists(), "{label}: no project was written");
    }
}

#[test]
fn import_atem_turns_program_graphics_into_timed_gaps() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write(
        "show.jsonl",
        "{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"cam_a.mp4\",\"startTimecode\":\"00:00:00:00\"},{\"_index_\":1,\"name\":\"Camera 2\",\"file\":\"cam_b.mp4\",\"startTimecode\":\"00:00:00:00\"},{\"_index_\":2,\"name\":\"Media Player 1\",\"startTimecode\":\"00:00:00:00\"}]}\n\
         {\"masterTimecode\":\"00:00:01:00\",\"mixEffectBlocks\":[{\"source\":2,\"onAir\":true}]}\n\
         {\"masterTimecode\":\"00:00:02:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}]}\n\
         {\"masterTimecode\":\"00:00:03:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":false}]}\n",
    );
    let out = s.run(&["import-atem", "show.jsonl", "--media", ".", "--fps", "30"]);
    let text = merged(&out);
    assert!(out.status.success(), "{text}");
    assert!(text.contains("imported as a gap"), "{text}");
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let segments = project["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .unwrap();
    assert_eq!(segments.len(), 3, "clip, gap, clip: {segments:?}");
    assert!(segments[1].get("Gap").is_some(), "{segments:?}");
    assert_eq!(project["groups"].as_array().unwrap().len(), 1);
    s.ok(&["export", "-o", "gaps.mp4"]);
    assert_eq!(s.frame_count("gaps.mp4"), 90, "the graphic keeps its 1 s");
}

#[test]
fn import_atem_closes_an_open_graphic_tail_from_the_manifest() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write(
        "show.jsonl",
        "{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"cam_a.mp4\",\"startTimecode\":\"00:00:00:00\"},{\"_index_\":1,\"name\":\"Camera 2\",\"file\":\"cam_b.mp4\",\"startTimecode\":\"00:00:00:00\"},{\"_index_\":2,\"name\":\"Media Player 1\"}]}\n\
         {\"masterTimecode\":\"00:00:01:00\",\"mixEffectBlocks\":[{\"source\":2,\"onAir\":true}]}\n",
    );
    s.write(
        "manifest.json",
        r#"{"timelineFps":30,"program":{"parts":[{"part":1,"duration":6}]}}"#,
    );
    let out = s.run(&[
        "import-atem",
        "show.jsonl",
        "--manifest",
        "manifest.json",
        "--media",
        ".",
        "--fps",
        "30",
    ]);
    let text = merged(&out);
    assert!(out.status.success(), "{text}");
    assert!(text.contains("imported as a gap"), "{text}");
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let segments = project["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .unwrap();
    assert_eq!(segments.len(), 2, "{segments:?}");
    assert!(segments[1].get("Gap").is_some(), "{segments:?}");
    s.ok(&["export", "-o", "open-graphic.mp4"]);
    assert_eq!(
        s.frame_count("open-graphic.mp4"),
        180,
        "the open graphic closes at 6 s"
    );
}

#[test]
fn import_atem_prefers_the_program_part_length_for_an_open_graphic() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write(
        "show.jsonl",
        "{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"cam_a.mp4\",\"startTimecode\":\"00:00:00:00\"},{\"_index_\":1,\"name\":\"Camera 2\",\"file\":\"cam_b.mp4\",\"startTimecode\":\"00:00:00:00\"},{\"_index_\":2,\"name\":\"Media Player 1\"}]}\n\
         {\"masterTimecode\":\"00:00:01:00\",\"mixEffectBlocks\":[{\"source\":2,\"onAir\":true}]}\n",
    );
    s.write(
        "manifest.json",
        r#"{"timelineFps":30,"isos":[{"cam":1,"part":1,"duration":5}],"program":{"parts":[{"part":1,"duration":6}]}}"#,
    );
    s.ok(&[
        "import-atem",
        "show.jsonl",
        "--manifest",
        "manifest.json",
        "--media",
        ".",
        "--fps",
        "30",
    ]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let segments = project["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .unwrap();
    assert_eq!(segments.len(), 2);
    s.ok(&["export", "-o", "program-length.mp4"]);
    assert_eq!(
        s.frame_count("program-length.mp4"),
        180,
        "the program part, not the 5 s ISO"
    );
}

#[test]
fn import_atem_skips_an_open_graphic_without_a_length() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write(
        "show.jsonl",
        "{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"cam_a.mp4\",\"startTimecode\":\"00:00:00:00\"},{\"_index_\":1,\"name\":\"Camera 2\",\"file\":\"cam_b.mp4\",\"startTimecode\":\"00:00:00:00\"},{\"_index_\":2,\"name\":\"Media Player 1\"}]}\n\
         {\"masterTimecode\":\"00:00:01:00\",\"mixEffectBlocks\":[{\"source\":2,\"onAir\":true}]}\n",
    );
    let out = s.run(&["import-atem", "show.jsonl", "--media", ".", "--fps", "30"]);
    let text = merged(&out);
    assert!(out.status.success(), "{text}");
    assert!(text.contains("no off-air marker or part length"), "{text}");
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let segments = project["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .unwrap();
    assert_eq!(segments.len(), 1, "{segments:?}");
}

#[test]
fn import_atem_reads_drp_and_infers_the_header_rate() {
    let s = Sandbox::new();
    atem_media(&s);
    let drp = ATEM_LOG.replacen(
        r#"{"version":1,"#,
        r#"{"version":1,"videoMode":"1080p24","#,
        1,
    );
    assert!(drp.contains(r#""videoMode":"1080p24""#));
    s.write("show.drp", &drp);
    s.ok(&["import-atem", "show.drp", "--media", "."]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(project["sequences"][0]["fps"], "24/1");
    let clips = project["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .unwrap();
    assert_eq!(clips.len(), 4, "the .drp log builds the same four cuts");

    // Explicit --fps wins over the header, and append keeps the project rate.
    let s = Sandbox::new();
    atem_media(&s);
    s.write("show.drp", &drp);
    s.ok(&["import-atem", "show.drp", "--media", ".", "--fps", "30"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(project["sequences"][0]["fps"], "30/1");
    s.ok(&["import-atem", "show.drp", "--media", ".", "--append"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(
        project["sequences"][0]["fps"], "30/1",
        "--append keeps the existing project's rate, not the header mode"
    );
}

#[test]
fn import_atem_refuses_no_rate_without_manifest_header_or_fps() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write("show.jsonl", ATEM_LOG);
    let out = s.run(&["import-atem", "show.jsonl", "--media", "."]);
    let text = merged(&out);
    assert!(!out.status.success(), "{text}");
    assert!(text.contains("no frame rate known"), "{text}");
    assert!(!s.file(P).exists(), "no project was written");
}

#[test]
fn import_atem_prefers_manifest_rate_and_falls_back_to_header() {
    let s = Sandbox::new();
    atem_media(&s);
    let drp = ATEM_LOG.replacen(
        r#"{"version":1,"#,
        r#"{"version":1,"videoMode":"1080p24","#,
        1,
    );
    s.write("show.drp", &drp);
    fs::create_dir_all(s.path().join(".clipgen")).unwrap();
    // A manifest with timelineFps beats a conflicting header videoMode.
    s.write(".clipgen/manifest.json", r#"{"timelineFps":30,"isos":[]}"#);
    s.ok(&["import-atem", "show.drp", "--media", "."]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(project["sequences"][0]["fps"], "30/1");

    // A manifest without timelineFps falls through to the header videoMode.
    let s = Sandbox::new();
    atem_media(&s);
    s.write("show.drp", &drp);
    fs::create_dir_all(s.path().join(".clipgen")).unwrap();
    s.write(".clipgen/manifest.json", r#"{"isos":[]}"#);
    s.ok(&["import-atem", "show.drp", "--media", "."]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(project["sequences"][0]["fps"], "24/1");
}

#[test]
fn import_atem_refuses_binary_resolve_drp_with_otio_hint() {
    let s = Sandbox::new();
    let binary = s.file("resolve-project.drp");
    fs::write(&binary, [0x50, 0x4b, 0x03, 0x04, 0xff, 0x00, 0xfe]).unwrap();
    let out = s.run(&["import-atem", "resolve-project.drp"]);
    let text = merged(&out);
    assert!(!out.status.success(), "{text}");
    assert!(text.contains("binary DaVinci Resolve project"), "{text}");
    assert!(text.contains("nile import-otio"), "{text}");
    assert!(!s.file(P).exists(), "no project was written");
}

#[test]
fn import_atem_map_wins_and_missing_media_is_typed() {
    let s = Sandbox::new();
    atem_media(&s);
    fs::copy(s.file("green.mp4"), s.file("mapped.mp4")).unwrap();
    s.write(
        "show.jsonl",
        "{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"cam_a.mp4\",\"startTimecode\":\"00:00:00:00\"}]}\n\
         {\"masterTimecode\":\"00:00:02:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":false}]}\n",
    );
    s.ok(&[
        "import-atem",
        "show.jsonl",
        "--media",
        ".",
        "--map",
        "Camera 1=mapped.mp4",
        "--fps",
        "30",
    ]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert!(
        project["media"][0]["path"]
            .as_str()
            .unwrap()
            .ends_with("mapped.mp4"),
        "explicit --map beats the declared file: {}",
        project["media"][0]["path"]
    );

    // The log's own directory beats --media; a missing camera is a typed refusal.
    let s = Sandbox::new();
    fs::create_dir_all(s.path().join("logs")).unwrap();
    fs::create_dir_all(s.path().join("media")).unwrap();
    fs::copy(s.file("red.mp4"), s.path().join("logs/cam_a.mp4")).unwrap();
    fs::copy(s.file("green.mp4"), s.path().join("media/cam_a.mp4")).unwrap();
    s.write(
        "logs/show.jsonl",
        "{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"cam_a.mp4\",\"startTimecode\":\"00:00:00:00\"}]}\n\
         {\"masterTimecode\":\"00:00:02:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":false}]}\n",
    );
    s.ok(&[
        "import-atem",
        "logs/show.jsonl",
        "--media",
        "media",
        "--fps",
        "30",
    ]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert!(
        project["media"][0]["path"]
            .as_str()
            .unwrap()
            .ends_with("logs/cam_a.mp4")
    );

    s.write(
        "logs/missing.jsonl",
        "{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"gone.mp4\",\"startTimecode\":\"00:00:00:00\"}]}\n",
    );
    let out = s.run(&[
        "import-atem",
        "logs/missing.jsonl",
        "--fps",
        "30",
        "--force",
    ]);
    let text = merged(&out);
    assert!(!out.status.success(), "{text}");
    assert!(text.contains("media for \"Camera 1\""), "{text}");
    let out = s.run(&[
        "import-atem",
        "logs/missing.jsonl",
        "--force",
        "--fps",
        "30",
        "--map",
        "nope",
    ]);
    let text = merged(&out);
    assert!(!out.status.success(), "{text}");
    assert!(text.contains("--map expects NAME=PATH"), "{text}");
}

#[test]
fn import_atem_append_keeps_canvas_tracks_and_resets_history() {
    let s = Sandbox::new();
    atem_media(&s);
    fs::copy(s.file("green.mp4"), s.file("audio_only.m4a")).unwrap();
    s.local_base();
    s.ok(&["track", "add", "audio"]);
    s.write("show.jsonl", ATEM_LOG);
    let history = nle_store::state::history_path(&s.file(P));
    std::fs::write(&history, b"{}").unwrap();
    assert!(
        history.is_file(),
        "a stale history sidecar exists before append"
    );
    s.ok(&[
        "import-atem",
        "show.jsonl",
        "--media",
        ".",
        "--append",
        "--audio",
        "audio_only.m4a",
    ]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let seq = &project["sequences"][0];
    assert_eq!(
        (&seq["video"]["width"], &seq["video"]["height"]),
        (&serde_json::json!(320), &serde_json::json!(240))
    );
    let tracks = seq["timeline"]["tracks"].as_array().unwrap();
    assert_eq!(tracks.len(), 2, "existing audio track was reused");
    assert_eq!(tracks[1]["kind"], "Audio");
    assert!(
        tracks[1]["segments"]
            .as_array()
            .unwrap()
            .iter()
            .any(|seg| seg.get("Clip").is_some()),
        "appended audio landed on the existing audio track"
    );
    assert!(
        !history.exists(),
        "whole-project import re-baselined history and removed the sidecar"
    );
}
