//! Behaviour: ATEM resolution and open-tail edge cases.

mod common;

use std::fs;

use common::*;

#[test]
fn import_atem_resolves_absolute_log_path_via_media_basename() {
    let s = Sandbox::new();
    fs::copy(s.file("red.mp4"), s.file("cam_a.mp4")).expect("copy media");
    let moved = s.file("moved/cam_a.mp4");
    let text = format!(
        "{{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"mixEffectBlocks\":[{{\"source\":0,\"onAir\":true}}],\"sources\":[{{\"_index_\":0,\"name\":\"Camera 1\",\"file\":{},\"startTimecode\":\"00:00:00:00\"}}]}}\n\
         {{\"masterTimecode\":\"00:00:01:00\",\"mixEffectBlocks\":[{{\"source\":0,\"onAir\":false}}]}}\n",
        serde_json::to_string(&moved.to_string_lossy()).unwrap()
    );
    s.write("show.jsonl", &text);
    s.ok(&["import-atem", "show.jsonl", "--media", ".", "--fps", "30"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert!(
        project["media"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["path"].as_str().unwrap_or("").ends_with("cam_a.mp4")),
        "absolute declared path fell back to --media basename: {project}"
    );
}

#[test]
fn import_atem_open_tail_dve_stops_at_the_program_end() {
    let s = Sandbox::new();
    fs::copy(
        common::fixtures::fixture_dir().join("cam_a.mp4"),
        s.file("long.mp4"),
    )
    .expect("copy longer fill media");
    s.write(
        "show.jsonl",
        "{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true,\"upstreamKeys\":[{\"keyType\":\"Luma\",\"onAir\":false,\"fillSource\":12,\"xSizePercent\":1.5,\"ySizePercent\":1.5,\"xPosPercent\":0.0,\"yPosPercent\":0.0,\"_index_\":0}]}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"green.mp4\",\"startTimecode\":\"00:00:00:00\"},{\"_index_\":1,\"name\":\"Camera 2\",\"file\":\"long.mp4\",\"startTimecode\":\"00:00:00:00\"}]}\n\
         {\"masterTimecode\":\"00:00:00:12\",\"mixEffectBlocks\":[{\"upstreamKeys\":[{\"keyType\":\"DVE\",\"fillSource\":1,\"_index_\":0}]}]}\n\
         {\"masterTimecode\":\"00:00:01:00\",\"mixEffectBlocks\":[{\"upstreamKeys\":[{\"onAir\":true,\"_index_\":0}]}]}\n",
    );
    s.ok(&["import-atem", "show.jsonl", "--media", ".", "--fps", "30"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .unwrap();
    let program = tracks[0]["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|segment| segment.get("Clip"))
        .expect("program clip");
    let overlay = tracks[1]["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|segment| segment.get("Clip"))
        .expect("overlay clip");
    assert_eq!(program["asset_out"], "5/1", "program camera is 5 s");
    assert_eq!(
        overlay["asset_out"], program["asset_out"],
        "open-tail DVE stops at the program tail, not the longer fill media"
    );
}

#[test]
fn import_atem_open_tail_dve_stops_at_clamped_program_tail_with_manifest() {
    let s = Sandbox::new();
    fs::copy(
        common::fixtures::fixture_dir().join("cam_a.mp4"),
        s.file("long.mp4"),
    )
    .expect("copy longer fill media");
    s.write(
        "show.jsonl",
        "{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true,\"upstreamKeys\":[{\"keyType\":\"Luma\",\"onAir\":false,\"fillSource\":12,\"xSizePercent\":1.5,\"ySizePercent\":1.5,\"xPosPercent\":0.0,\"yPosPercent\":0.0,\"_index_\":0}]}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"green.mp4\",\"startTimecode\":\"00:00:00:00\"},{\"_index_\":1,\"name\":\"Camera 2\",\"file\":\"long.mp4\",\"startTimecode\":\"00:00:00:00\"}]}\n\
         {\"masterTimecode\":\"00:00:00:12\",\"mixEffectBlocks\":[{\"upstreamKeys\":[{\"keyType\":\"DVE\",\"fillSource\":1,\"_index_\":0}]}]}\n\
         {\"masterTimecode\":\"00:00:01:00\",\"mixEffectBlocks\":[{\"upstreamKeys\":[{\"onAir\":true,\"_index_\":0}]}]}\n",
    );
    s.write(
        "manifest.json",
        r#"{"timelineFps":30,"isos":[{"cam":1,"part":1,"file":"green.mp4","duration":10}]}"#,
    );
    s.ok(&[
        "import-atem",
        "show.jsonl",
        "--media",
        ".",
        "--manifest",
        "manifest.json",
        "--fps",
        "30",
    ]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .unwrap();
    let program = tracks[0]["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|segment| segment.get("Clip"))
        .expect("program clip");
    let overlay = tracks[1]["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|segment| segment.get("Clip"))
        .expect("overlay clip");
    assert_eq!(program["asset_out"], "5/1", "program clamped to media");
    assert_eq!(
        overlay["asset_out"], program["asset_out"],
        "open-tail DVE follows the clamped program tail, not manifest length"
    );
}

#[test]
fn import_atem_missing_index_keeps_part_files() {
    let s = Sandbox::new();
    fs::copy(s.file("red.mp4"), s.file("cam_a.mp4")).unwrap();
    fs::copy(s.file("green.mp4"), s.file("cam_b.mp4")).unwrap();
    s.write(
        "show.jsonl",
        "{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"name\":\"Camera 1\",\"file\":\"cam_a.mp4\",\"startTimecode\":\"00:00:00:00\"}]}\n\
         {\"masterTimecode\":\"00:00:02:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":false}]}\n\
         {\"version\":1,\"masterTimecode\":\"00:00:04:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"name\":\"Camera 1\",\"file\":\"cam_b.mp4\",\"startTimecode\":\"00:00:04:00\"}]}\n\
         {\"masterTimecode\":\"00:00:06:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":false}]}\n",
    );
    s.ok(&["import-atem", "show.jsonl", "--media", ".", "--fps", "30"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let media = project["media"].as_array().expect("media");
    let name_of = |asset_id: u64| -> String {
        media
            .iter()
            .find(|a| a["id"].as_u64() == Some(asset_id))
            .and_then(|a| a["path"].as_str())
            .and_then(|p| p.rsplit('/').next())
            .unwrap_or_default()
            .to_string()
    };
    let clips: Vec<&serde_json::Value> =
        project["sequences"][0]["timeline"]["tracks"][0]["segments"]
            .as_array()
            .expect("segments")
            .iter()
            .filter_map(|s| s.get("Clip"))
            .collect();
    assert_eq!(clips.len(), 2, "{project}");
    assert_eq!(name_of(clips[0]["asset"].as_u64().unwrap()), "cam_a.mp4");
    assert_eq!(name_of(clips[1]["asset"].as_u64().unwrap()), "cam_b.mp4");
}
