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

/// Put the 2 s audio fixture under the show's `Audio Source Files/` name.
fn audio_stem(s: &Sandbox, name: &str) {
    let dir = s.path().join("Audio Source Files");
    fs::create_dir_all(&dir).unwrap();
    fs::copy(s.file("audio_only.m4a"), dir.join(name)).expect("copy stem");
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
fn import_atem_prefers_canonical_mic_1_over_copies_and_later_parts() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write("show.jsonl", ATEM_LOG);
    // `(` sorts before `0` bytewise, so only the canonical rank saves `01`.
    audio_stem(&s, "show MIC 1 (copy).wav");
    audio_stem(&s, "show MIC 1 02.wav");
    audio_stem(&s, "show MIC 1 01.wav");
    s.ok(&["import-atem", "show.jsonl", "--media", ".", "--fps", "30"]);
    let project = project_json(&s);
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .unwrap();
    let path = audio_asset_path(&project, &tracks[1]);
    assert!(path.ends_with("show MIC 1 01.wav"), "{path}");

    // Without a canonical name, the first sorted match still counts.
    let s = Sandbox::new();
    atem_media(&s);
    s.write("show.jsonl", ATEM_LOG);
    audio_stem(&s, "show MIC 1 02.wav");
    s.ok(&["import-atem", "show.jsonl", "--media", ".", "--fps", "30"]);
    let project = project_json(&s);
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .unwrap();
    assert_eq!(tracks[1]["kind"], "Audio");
    assert!(audio_asset_path(&project, &tracks[1]).ends_with("show MIC 1 02.wav"));
}

#[test]
fn import_atem_accepts_case_and_punctuation_variants_of_mic_1() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write("show.jsonl", ATEM_LOG);
    audio_stem(&s, "show_MIC-1_01.WAV");
    s.ok(&["import-atem", "show.jsonl", "--media", ".", "--fps", "30"]);
    let project = project_json(&s);
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .unwrap();
    assert_eq!(tracks.len(), 2);
    assert_eq!(tracks[1]["kind"], "Audio");
    assert!(audio_asset_path(&project, &tracks[1]).ends_with("show_MIC-1_01.WAV"));
}

#[test]
fn import_atem_append_auto_mic_1_reuses_audio_track() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write("show.jsonl", ATEM_LOG);
    audio_stem(&s, "show MIC 1 01.wav");
    s.local_base();
    s.ok(&["track", "add", "audio"]);
    s.ok(&["import-atem", "show.jsonl", "--media", ".", "--append"]);

    let project = project_json(&s);
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .unwrap();
    assert_eq!(tracks.len(), 2, "the existing audio track was reused");
    assert_eq!(tracks[1]["kind"], "Audio");
    assert!(
        tracks[1]["segments"]
            .as_array()
            .unwrap()
            .iter()
            .any(|seg| seg.get("Clip").is_some()),
        "the auto-picked stem landed on the existing audio track"
    );
}
