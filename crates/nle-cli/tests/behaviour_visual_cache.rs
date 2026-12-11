//! Behaviour: the agent-facing visual cache.
//!
//! `nile frames --clip` writes source stills keyed by clip and source frame
//! under the project cache; the manifest is the refresh authority.

mod common;

use common::*;
use std::fs;

// The agent-facing visual cache: a clip window keyed by clip id and source
// frame, under the project cache, with the manifest as the refresh authority.
#[test]
fn frames_clip_cache_keys_by_clip_and_source_frame_and_prunes_stale() {
    let s = Sandbox::new();
    s.base(); // red 0–2 (asset 1), green 2–4 (asset 2), blue 4–6
    let manifest_path = s
        .ok(&[
            "frames", "--clip", "2", "--fps", "2", "--width", "8", "--height", "6", "--cache",
        ])
        .trim()
        .to_string();
    let manifest_path = std::path::PathBuf::from(manifest_path);
    let cache = s.cache_dir().join("visual").join("seq-1-clip-2");
    assert_eq!(
        manifest_path,
        cache.join("manifest.json"),
        "the cache path is stable"
    );

    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).expect("manifest"))
            .expect("manifest json");
    assert_eq!(manifest["version"], 2);
    assert_eq!(manifest["clip"]["sequence"], 1);
    assert_eq!(manifest["clip"]["id"], 2);
    assert_eq!(manifest["clip"]["asset"], 2);
    assert_eq!(manifest["clip"]["source_in"], "0/1");
    assert_eq!(manifest["clip"]["source_out"], "2/1");
    assert_eq!(manifest["clip"]["timeline_start"], "2/1");
    assert_eq!(manifest["clip"]["timeline_end"], "4/1");
    assert_eq!(manifest["clip"]["speed"], "1/1");

    let frames = manifest["frames"].as_array().expect("frames");
    assert_eq!(frames.len(), 4, "2 s at 2 fps");
    for (index, frame) in frames.iter().enumerate() {
        assert_eq!(frame["source_frame"], (index * 15) as u64, "30 fps source");
        assert_eq!(
            frame["timeline_frame"],
            (60 + index * 15) as u64,
            "clip starts at 2 s on a 30 fps grid"
        );
        assert_eq!(
            frame["timeline_time"],
            ["2/1", "5/2", "3/1", "7/2"][index],
            "0.5 s source steps at 1×"
        );
        assert!(cache.join(frame["file"].as_str().expect("file")).is_file());
    }

    // Re-running at a lower rate is the refresh: the manifest shrinks and the
    // old fourth still is pruned, not left as a stale cache entry.
    s.ok(&[
        "frames", "--clip", "2", "--fps", "1", "--width", "8", "--height", "6", "--cache",
    ]);
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).expect("manifest"))
            .expect("manifest json");
    assert_eq!(manifest["frames"].as_array().expect("frames").len(), 2);
    assert!(cache.join("frame_0000.ppm").is_file());
    assert!(!cache.join("frame_0003.ppm").exists(), "stale still pruned");

    // --refresh discards and rewrites the entry, including foreign droppings.
    fs::write(cache.join("sentinel"), b"x").expect("sentinel");
    s.ok(&[
        "frames",
        "--clip",
        "2",
        "--fps",
        "1",
        "--width",
        "8",
        "--height",
        "6",
        "--cache",
        "--refresh",
    ]);
    assert!(
        !cache.join("sentinel").exists(),
        "--refresh clears the entry"
    );
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).expect("manifest"))
            .expect("manifest json");
    assert_eq!(manifest["frames"].as_array().expect("frames").len(), 2);
}

#[test]
fn frames_refuses_cache_without_clip() {
    let s = Sandbox::new();
    s.base();
    let out = s.err(&["frames", "--asset", "1", "--cache"]);
    assert!(
        out.contains("--cache needs --clip"),
        "the typed refusal, not clap or a panic:\n{out}"
    );
    assert!(
        !out.contains("panicked"),
        "a refused run must not panic:\n{out}"
    );
}

// A clip id is not an asset id, a timeline second, or a segment index.
#[test]
fn frames_clip_identity_is_not_the_fixture_coincidence() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "2"]);
    s.ok(&["add", "red.mp4", "--at", "2", "--in", "0", "--out", "2"]);
    s.ok(&["add", "green.mp4", "--at", "4", "--in", "0", "--out", "2"]);
    let manifest_path = s
        .ok(&[
            "frames",
            "--clip",
            "2",
            "--fps",
            "2",
            "--width",
            "8",
            "--height",
            "6",
            "--out",
            s.file("identity").to_str().expect("path"),
        ])
        .trim()
        .to_string();
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(manifest_path).expect("manifest")).expect("manifest json");
    assert_eq!(manifest["clip"]["id"], 2);
    assert_eq!(
        manifest["clip"]["asset"], 1,
        "clip #2 is the second red clip"
    );
    assert_eq!(manifest["clip"]["timeline_start"], "2/1");
    assert!(
        manifest["source"]["source"]
            .as_str()
            .is_some_and(|path| path.ends_with("red.mp4")),
        "{}",
        manifest["source"]
    );
}

// A retime separates the timeline mapping from a raw source-time read.
#[test]
fn frames_clip_timeline_mapping_follows_the_rate() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["speed", "2", "200"]);
    let manifest_path = s
        .ok(&[
            "frames",
            "--clip",
            "2",
            "--fps",
            "2",
            "--width",
            "8",
            "--height",
            "6",
            "--out",
            s.file("retimed").to_str().expect("path"),
        ])
        .trim()
        .to_string();
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(manifest_path).expect("manifest")).expect("manifest json");
    let frames = manifest["frames"].as_array().expect("frames");
    for (index, frame) in frames.iter().enumerate() {
        assert_eq!(frame["timeline_time"], ["2/1", "9/4", "5/2", "11/4"][index]);
        assert_eq!(frame["timeline_frame"], [60, 68, 75, 83][index]);
    }
}

// source_frame is the asset's own frame index, not the project grid.
#[test]
fn frames_clip_source_frame_uses_the_asset_rate() {
    let s = Sandbox::new();
    s.base();
    let manifest_path = s
        .ok(&[
            "frames",
            "--clip",
            "3",
            "--fps",
            "2",
            "--width",
            "8",
            "--height",
            "6",
            "--out",
            s.file("rate").to_str().expect("path"),
        ])
        .trim()
        .to_string();
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(manifest_path).expect("manifest")).expect("manifest json");
    let frames = manifest["frames"].as_array().expect("frames");
    for (index, frame) in frames.iter().enumerate() {
        assert_eq!(
            frame["source_frame"],
            (index * 30) as u64,
            "59.94 fps source"
        );
    }
}

// A clip on a second video track still resolves its own timeline start.
#[test]
fn frames_clip_finds_a_second_track() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["track", "add", "video"]);
    s.ok(&["add", "red.mp4", "--track", "2", "--in", "0", "--out", "2"]);
    let manifest_path = s
        .ok(&[
            "frames",
            "--clip",
            "1",
            "--fps",
            "2",
            "--width",
            "8",
            "--height",
            "6",
            "--out",
            s.file("overlay").to_str().expect("path"),
        ])
        .trim()
        .to_string();
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(manifest_path).expect("manifest")).expect("manifest json");
    assert_eq!(manifest["clip"]["timeline_start"], "0/1");
}

#[test]
fn frames_refuses_a_sub_frame_window_before_writing() {
    let s = Sandbox::new();
    s.base();
    let out = s.file("subframe");
    let err = s.err(&[
        "frames",
        "--asset",
        "1",
        "--duration",
        "0.001",
        "--out",
        out.to_str().expect("path"),
    ]);
    assert!(err.contains("shorter than one frame"), "{err}");
    assert!(!out.exists(), "a refused run writes nothing");
}

// Segment ids repeat per sequence, so `--sequence` selects the owner; the
// cache path and manifest must name it, and the sequence's own fps drives
// `timeline_frame`.
#[test]
fn frames_clip_addresses_a_second_sequence() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["sequence", "add", "second", "--fps", "24"]);
    s.ok(&["sequence", "use", "2"]);
    s.ok(&["add", "green.mp4", "--in", "0", "--out", "2"]);
    s.ok(&["sequence", "use", "1"]);

    let project: serde_json::Value = serde_json::from_str(&s.read(P)).expect("project json");
    let second = project["sequences"]
        .as_array()
        .expect("sequences")
        .iter()
        .find(|seq| seq["id"] == 2)
        .expect("sequence #2");
    let id = second["timeline"]["tracks"][0]["segments"][0]["Clip"]["id"]
        .as_u64()
        .expect("the second sequence's clip id")
        .to_string();
    let manifest_path = s
        .ok(&[
            "frames",
            "--clip",
            &id,
            "--sequence",
            "2",
            "--fps",
            "2",
            "--width",
            "8",
            "--height",
            "6",
            "--cache",
        ])
        .trim()
        .to_string();
    assert!(
        manifest_path.contains(&format!("seq-2-clip-{id}")),
        "the cache key names the owning sequence: {manifest_path}"
    );
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).expect("manifest"))
            .expect("manifest json");
    assert_eq!(manifest["clip"]["sequence"], 2);
    assert_eq!(manifest["clip"]["timeline_start"], "0/1");
    let frames = manifest["frames"].as_array().expect("frames");
    assert_eq!(
        frames
            .iter()
            .map(|f| f["timeline_frame"].as_u64().expect("frame"))
            .collect::<Vec<_>>(),
        vec![0, 12, 24, 36],
        "sequence #2's 24 fps grid, not the active 30 fps"
    );
}

// `--sequence` without `--clip` is a caller mistake, not a silently ignored
// flag (clap's `requires` does not fire when the targets conflict).
#[test]
fn frames_refuses_sequence_without_clip() {
    let s = Sandbox::new();
    s.base();
    let out = s.err(&[
        "frames",
        "--asset",
        "1",
        "--sequence",
        "2",
        "--out",
        "asset99",
    ]);
    assert!(out.contains("--sequence needs --clip"), "{out}");
    assert!(!s.file("asset99").exists(), "a refused run writes nothing");
}

// The entry owns its manifest: `--cache --manifest` must refuse before
// sampling, leaving no half-owned entry.
#[test]
fn frames_refuses_a_cache_manifest_elsewhere() {
    let s = Sandbox::new();
    s.base();
    let out = s.err(&[
        "frames",
        "--clip",
        "1",
        "--cache",
        "--manifest",
        "elsewhere.json",
    ]);
    assert!(
        out.contains("--manifest cannot move the cache manifest"),
        "{out}"
    );
    assert!(
        !s.cache_dir().join("visual").exists(),
        "a refused run writes no cache entry"
    );
}

// A plain `--out` directory is the caller's: the stale-frame sweep belongs to
// the cache entry only.
#[test]
fn a_plain_out_run_keeps_a_users_frame_ppm() {
    let s = Sandbox::new();
    s.base();
    let out = s.file("evidence");
    fs::create_dir_all(&out).expect("out dir");
    let keep = out.join("frame_9999.ppm");
    fs::write(&keep, b"user file").expect("user still");

    s.ok(&[
        "frames",
        "--asset",
        "1",
        "--start",
        "0",
        "--duration",
        "1",
        "--fps",
        "1",
        "--width",
        "8",
        "--height",
        "6",
        "--out",
        out.to_str().expect("utf8"),
    ]);
    assert!(
        keep.exists(),
        "a plain --out run must not prune user stills"
    );
}
