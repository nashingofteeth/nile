//! Behaviour: `import-atem` audio defaults (MIC 1 stem auto-pick, opt-outs).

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

/// Put a fixture under the show's `Audio Source Files/` name (2 s audio).
fn audio_stem(s: &Sandbox, name: &str) {
    audio_stem_from(s, name, "audio_only.m4a");
}

fn audio_stem_from(s: &Sandbox, name: &str, from: &str) {
    let dir = s.path().join("Audio Source Files");
    fs::create_dir_all(&dir).unwrap();
    fs::copy(s.file(from), dir.join(name)).expect("copy stem");
}

fn project_json(s: &Sandbox) -> serde_json::Value {
    serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON")
}

fn audio_asset_path(project: &serde_json::Value, track: &serde_json::Value) -> String {
    let asset = track["segments"][0]["Clip"]["asset"].as_u64().unwrap() as usize;
    project["media"][asset - 1]["path"]
        .as_str()
        .expect("asset path")
        .to_string()
}

#[test]
fn import_atem_auto_picks_mic_1_stem() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write("show.jsonl", ATEM_LOG);
    audio_stem(&s, "show MIC 1 01.wav");
    let out = s.run(&["import-atem", "show.jsonl", "--media", ".", "--fps", "30"]);
    let text = merged(&out);
    assert!(out.status.success(), "{text}");
    assert!(
        text.contains("show MIC 1 01.wav is shorter than the timeline"),
        "{text}"
    );

    let project = project_json(&s);
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .unwrap();
    assert_eq!(tracks.len(), 2, "the MIC 1 stem lands on a new audio track");
    assert_eq!(tracks[1]["kind"], "Audio");
    let audio = &tracks[1]["segments"][0]["Clip"];
    assert_eq!(audio["asset_in"], "0/1");
    assert_eq!(
        audio["asset_out"], "2/1",
        "the 2 s stem is clamped to its length"
    );
    let path = audio_asset_path(&project, &tracks[1]);
    assert!(
        path.ends_with("Audio Source Files/show MIC 1 01.wav"),
        "{path}"
    );
}

#[test]
fn import_atem_without_mic_1_stem_is_video_only() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write("show.jsonl", ATEM_LOG);
    // Near misses only: MIC 10, MIC 2, a hidden AppleDouble and a non-WAV.
    audio_stem(&s, "show MIC 10 01.wav");
    audio_stem(&s, "show MIC 2 01.wav");
    audio_stem(&s, "._show MIC 1 01.wav");
    audio_stem(&s, "show MIC 1 01.txt");
    s.ok(&["import-atem", "show.jsonl", "--media", ".", "--fps", "30"]);

    let project = project_json(&s);
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .unwrap();
    assert_eq!(tracks.len(), 1, "no MIC 1 stem means no audio track");
    assert!(tracks.iter().all(|t| t["kind"] != "Audio"));
    assert!(
        project["media"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| !m["path"].as_str().unwrap().ends_with(".wav")),
        "no audio asset was pooled"
    );
}

#[test]
fn import_atem_audio_flag_overrides_mic_1_and_no_audio_skips_it() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write("show.jsonl", ATEM_LOG);
    audio_stem(&s, "show MIC 1 01.wav");
    fs::copy(s.file("audio_only.m4a"), s.file("other.m4a")).unwrap();
    s.ok(&[
        "import-atem",
        "show.jsonl",
        "--media",
        ".",
        "--fps",
        "30",
        "--audio",
        "other.m4a",
    ]);
    let project = project_json(&s);
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .unwrap();
    assert_eq!(tracks.len(), 2);
    let path = audio_asset_path(&project, &tracks[1]);
    assert!(
        path.ends_with("other.m4a"),
        "--audio must win over the auto pick: {path}"
    );

    let s = Sandbox::new();
    atem_media(&s);
    s.write("show.jsonl", ATEM_LOG);
    audio_stem(&s, "show MIC 1 01.wav");
    s.ok(&[
        "import-atem",
        "show.jsonl",
        "--media",
        ".",
        "--fps",
        "30",
        "--no-audio",
    ]);
    let project = project_json(&s);
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .unwrap();
    assert_eq!(tracks.len(), 1, "--no-audio skips the MIC 1 stem");

    let out = s.run(&[
        "import-atem",
        "show.jsonl",
        "--media",
        ".",
        "--fps",
        "30",
        "--audio",
        "audio_only.m4a",
        "--no-audio",
        "--force",
    ]);
    let text = merged(&out);
    assert_eq!(out.status.code(), Some(2), "{text}");
    assert!(text.contains("--no-audio"), "{text}");
}

#[test]
fn import_atem_concatenates_mic_1_parts_in_part_order() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write("show.jsonl", ATEM_LOG);
    // A copy is not a part; 02 is a 5 s stem (red.mp4) filling 2..7 s; 03
    // starts past the 7 s timeline and must not be pooled.
    audio_stem(&s, "show MIC 1 (copy).wav");
    audio_stem(&s, "show MIC 1 01.wav");
    audio_stem_from(&s, "show MIC 1 02.wav", "red.mp4");
    audio_stem(&s, "show MIC 1 03.wav");
    let out = s.run(&["import-atem", "show.jsonl", "--media", ".", "--fps", "30"]);
    let text = merged(&out);
    assert!(out.status.success(), "{text}");
    assert!(!text.contains("shorter than the timeline"), "{text}");

    let project = project_json(&s);
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .unwrap();
    assert_eq!(tracks.len(), 2, "all parts share one audio track");
    assert_eq!(tracks[1]["kind"], "Audio");
    let clips: Vec<&serde_json::Value> = tracks[1]["segments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|seg| &seg["Clip"])
        .collect();
    assert_eq!(clips.len(), 2, "parts 01 and 02; the copy and 03 are out");
    for (clip, want) in clips.iter().zip(["show MIC 1 01.wav", "show MIC 1 02.wav"]) {
        let asset = clip["asset"].as_u64().unwrap() as usize;
        let path = project["media"][asset - 1]["path"].as_str().unwrap();
        assert!(path.ends_with(want), "{path}");
        assert_eq!(clip["asset_in"], "0/1", "each part starts at its own 0");
    }
    assert_eq!(clips[0]["asset_out"], "2/1");
    assert_eq!(clips[1]["asset_out"], "5/1");
    let pooled: Vec<&str> = project["media"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["path"].as_str().unwrap())
        .collect();
    assert!(
        pooled
            .iter()
            .all(|p| !p.contains("(copy)") && !p.contains(" 03.wav")),
        "{pooled:?}"
    );

    // A short multi-part sequence warns with the last placed stem's name.
    let s = Sandbox::new();
    atem_media(&s);
    s.write("show.jsonl", ATEM_LOG);
    audio_stem(&s, "show MIC 1 01.wav");
    audio_stem(&s, "show MIC 1 02.wav");
    let out = s.run(&["import-atem", "show.jsonl", "--media", ".", "--fps", "30"]);
    let text = merged(&out);
    assert!(
        text.contains("show MIC 1 02.wav is shorter than the timeline"),
        "{text}"
    );
    let project = project_json(&s);
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .unwrap();
    let out_points: Vec<&str> = tracks[1]["segments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|seg| seg["Clip"]["asset_out"].as_str().unwrap())
        .collect();
    assert_eq!(
        out_points,
        vec!["2/1", "2/1"],
        "the 2 s parts sit back to back"
    );
}

#[test]
fn import_atem_accepts_single_part_and_case_variants() {
    // A lone part 02 is still the first (only) stem.
    let s = Sandbox::new();
    atem_media(&s);
    s.write("show.jsonl", ATEM_LOG);
    audio_stem(&s, "show MIC 1 02.wav");
    let out = s.run(&["import-atem", "show.jsonl", "--media", ".", "--fps", "30"]);
    let text = merged(&out);
    assert!(
        text.contains("show MIC 1 02.wav is shorter than the timeline"),
        "{text}"
    );
    let project = project_json(&s);
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .unwrap();
    assert_eq!(tracks[1]["kind"], "Audio");
    assert!(audio_asset_path(&project, &tracks[1]).ends_with("show MIC 1 02.wav"));

    // Case-insensitive extension, punctuation separators, no part number.
    let s = Sandbox::new();
    atem_media(&s);
    s.write("show.jsonl", ATEM_LOG);
    audio_stem(&s, "show_MIC-1.WAV");
    s.ok(&["import-atem", "show.jsonl", "--media", ".", "--fps", "30"]);
    let project = project_json(&s);
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .unwrap();
    assert_eq!(tracks.len(), 2);
    assert_eq!(tracks[1]["kind"], "Audio");
    assert!(audio_asset_path(&project, &tracks[1]).ends_with("show_MIC-1.WAV"));
}

#[test]
fn import_atem_numeric_copy_suffix_is_not_a_part() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write("show.jsonl", ATEM_LOG);
    // `(1)` tokenizes as one parenthesized token, not the digit 1.
    audio_stem(&s, "show MIC 1 (1).wav");
    audio_stem(&s, "show MIC 1 01.wav");
    audio_stem_from(&s, "show MIC 1 02.wav", "red.mp4");
    s.ok(&["import-atem", "show.jsonl", "--media", ".", "--fps", "30"]);
    let project = project_json(&s);
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .unwrap();
    let clips: Vec<&serde_json::Value> = tracks[1]["segments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|seg| &seg["Clip"])
        .collect();
    assert_eq!(clips.len(), 2, "the (1) copy is not a part");
    for (clip, want) in clips.iter().zip(["show MIC 1 01.wav", "show MIC 1 02.wav"]) {
        let asset = clip["asset"].as_u64().unwrap() as usize;
        let path = project["media"][asset - 1]["path"].as_str().unwrap();
        assert!(path.ends_with(want), "{path}");
    }
    assert!(
        project["media"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| !m["path"].as_str().unwrap().contains("(1)")),
        "the copy was never pooled"
    );
}

#[test]
fn import_atem_trims_a_part_longer_than_the_remaining_timeline() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write("show.jsonl", ATEM_LOG);
    audio_stem_from(&s, "show MIC 1 01.wav", "red.mp4"); // 5 s
    audio_stem_from(&s, "show MIC 1 02.wav", "red.mp4"); // 5 s, only 2 s left
    let out = s.run(&["import-atem", "show.jsonl", "--media", ".", "--fps", "30"]);
    let text = merged(&out);
    assert!(out.status.success(), "{text}");
    assert!(!text.contains("shorter than the timeline"), "{text}");
    let project = project_json(&s);
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .unwrap();
    let outs: Vec<&str> = tracks[1]["segments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|seg| seg["Clip"]["asset_out"].as_str().unwrap())
        .collect();
    assert_eq!(outs, vec!["5/1", "2/1"], "part 02 is trimmed to 2 s");
}

#[test]
fn import_atem_duplicate_part_numbers_keep_the_first_path() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write("show.jsonl", ATEM_LOG);
    audio_stem(&s, "show MIC 1 01.wav"); // 2 s; `01` sorts before `1`
    audio_stem_from(&s, "show MIC 1 1.wav", "red.mp4"); // 5 s, same part 1
    s.ok(&["import-atem", "show.jsonl", "--media", ".", "--fps", "30"]);
    let project = project_json(&s);
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .unwrap();
    let clips = tracks[1]["segments"].as_array().unwrap();
    assert_eq!(clips.len(), 1, "one clip per part number");
    let asset = clips[0]["Clip"]["asset"].as_u64().unwrap() as usize;
    let path = project["media"][asset - 1]["path"].as_str().unwrap();
    assert!(path.ends_with("show MIC 1 01.wav"), "{path}");
    assert!(
        project["media"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| !m["path"].as_str().unwrap().ends_with(" 1.wav")),
        "the duplicate part was never pooled"
    );
}

#[test]
fn import_atem_snaps_part_boundaries_to_whole_frames() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write("show.jsonl", ATEM_LOG);
    audio_stem_from(&s, "show MIC 1 01.wav", "blue.mp4"); // 5.005 s -> 150 frames
    audio_stem(&s, "show MIC 1 02.wav"); // 2 s -> 60 frames
    let out = s.run(&["import-atem", "show.jsonl", "--media", ".", "--fps", "30"]);
    let text = merged(&out);
    assert!(out.status.success(), "{text}");
    assert!(!text.contains("shorter than the timeline"), "{text}");
    assert!(!text.contains("clip #"), "no save-time clamp note: {text}");
    let project = project_json(&s);
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .unwrap();
    let outs: Vec<&str> = tracks[1]["segments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|seg| seg["Clip"]["asset_out"].as_str().unwrap())
        .collect();
    assert_eq!(
        outs,
        vec!["5/1", "2/1"],
        "part 02 starts on the 150-frame boundary"
    );
}

#[test]
fn import_atem_append_auto_mic_1_reuses_audio_track() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write("show.jsonl", ATEM_LOG);
    audio_stem(&s, "show MIC 1 01.wav");
    audio_stem_from(&s, "show MIC 1 02.wav", "red.mp4");
    s.local_base();
    s.ok(&["track", "add", "audio"]);
    s.ok(&["import-atem", "show.jsonl", "--media", ".", "--append"]);

    let project = project_json(&s);
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .unwrap();
    assert_eq!(tracks.len(), 2, "the existing audio track was reused");
    assert_eq!(tracks[1]["kind"], "Audio");
    let clips: Vec<&serde_json::Value> = tracks[1]["segments"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|seg| seg.get("Clip"))
        .collect();
    assert_eq!(clips.len(), 2, "both parts landed on the existing track");
    let outs: Vec<&str> = clips
        .iter()
        .map(|clip| clip["asset_out"].as_str().unwrap())
        .collect();
    assert_eq!(outs, vec!["2/1", "5/1"], "part order and lengths are kept");
    for (clip, want) in clips.iter().zip(["show MIC 1 01.wav", "show MIC 1 02.wav"]) {
        let asset = clip["asset"].as_u64().unwrap() as usize;
        let path = project["media"][asset - 1]["path"].as_str().unwrap();
        assert!(path.ends_with(want), "{path}");
    }
}
