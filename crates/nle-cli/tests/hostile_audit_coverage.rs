//! Hostile edge coverage added by the 2026-12-30 audit triage (S13).

mod common;

use common::*;
use serde_json::Value;

fn assert_loads_on(s: &Sandbox, label: &str, project: &str, context: &str) {
    let loaded = <nle_core::Project as nle_store::ProjectStore>::load(&s.file(project))
        .unwrap_or_else(|e| panic!("[{label}] bad project: {e}\n{context}"));
    let secs = nle_core::secs_f64(&loaded.timeline.end());
    assert!(
        (0.0..1e9).contains(&secs),
        "[{label}] left a corrupt length {secs}"
    );
}

#[test]
fn sub_frame_cli_durations_refuse() {
    let s = Sandbox::new();
    s.base();
    for argv in [
        &["gap", "--at", "1", "--dur", "0.001"][..],
        &["transition", "--at", "3", "--dur", "0.001"][..],
        &["text", "add", "Hi", "--at", "1", "--dur", "0.001"][..],
        &["adjustment", "add", "--at", "1", "--dur", "0.001"][..],
    ] {
        let out = s.run(argv);
        let text = merged(&out);
        assert!(!text.contains("panicked"), "{argv:?}: {text}");
        assert_eq!(out.status.code(), Some(1), "{argv:?}: {text}");
        assert!(text.contains("frame"), "{argv:?}: {text}");
        s.assert_loads("sub-frame CLI duration", &text);
    }
}

#[test]
fn sub_frame_add_out_drops_the_sliver() {
    let s = Sandbox::new();
    s.base();
    let before: Value = serde_json::from_str(&s.read(P)).expect("project");
    let segments = before["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .expect("segments")
        .len();
    let out = s.run(&["add", "red.mp4", "--in", "0", "--out", "0.001"]);
    let text = merged(&out);
    assert!(!text.contains("panicked"), "{text}");
    assert_eq!(out.status.code(), Some(0), "accepted sliver drop: {text}");
    assert!(text.contains("holds no whole frame"), "{text}");
    s.assert_loads("sub-frame add --out", &text);
    let after: Value = serde_json::from_str(&s.read(P)).expect("project");
    assert_eq!(
        after["sequences"][0]["timeline"]["tracks"][0]["segments"]
            .as_array()
            .expect("segments")
            .len(),
        segments,
        "the sub-frame sliver is not left on the track"
    );
}

#[test]
fn zero_byte_media_detect_edl_and_otio_refuse() {
    let s = Sandbox::new();
    s.base();
    std::fs::write(s.file("empty.mp4"), b"").unwrap();
    s.write(
        "empty.edl",
        "TITLE: empty\nFCM: NON-DROP FRAME\n\n\
         001  AX  V  C  00:00:00:00 00:00:01:00 01:00:00:00 01:00:01:00\n\
         * FROM CLIP NAME: empty.mp4\n",
    );
    s.write(
        "empty.otio",
        r#"{ "OTIO_SCHEMA": "Timeline.1", "tracks": { "OTIO_SCHEMA": "Stack.1", "children": [
          { "OTIO_SCHEMA": "Track.1", "kind": "Video", "children": [
            { "OTIO_SCHEMA": "Clip.1", "name": "empty",
              "media_reference": { "OTIO_SCHEMA": "ExternalReference.1", "target_url": "empty.mp4" },
              "source_range": { "OTIO_SCHEMA": "TimeRange.1",
                "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 30, "value": 0 },
                "duration": { "OTIO_SCHEMA": "RationalTime.1", "rate": 30, "value": 30 } } }
          ] } ] } }"#,
    );
    for argv in [
        &["detect-edits", "empty.mp4", "--force", "--fps", "30"][..],
        &["import-edl", "empty.edl", "--media", ".", "--force"][..],
        &["import-otio", "empty.otio", "--force"][..],
    ] {
        let out = s.run(argv);
        let text = merged(&out);
        assert!(!text.contains("panicked"), "{argv:?}: {text}");
        assert_eq!(out.status.code(), Some(1), "{argv:?}: {text}");
        s.assert_loads("zero-byte media", &text);
    }
}

#[test]
fn absurd_fps_import_otio_and_atem() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["export-otio", "one.otio"]);
    s.write(
        "one.jsonl",
        "{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"red.mp4\",\"startTimecode\":\"00:00:00:00\"}]}\n\
         {\"masterTimecode\":\"00:00:01:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":false}]}\n",
    );

    // OTIO accepts the extreme rate on this branch and keeps the timeline
    // shape; the project must load and still carry the imported assets.
    let otio = s.run_on(
        "otio-fps.json",
        &[
            "import-otio",
            "one.otio",
            "--fps",
            "9223372036854775807/86400",
            "--force",
        ],
    );
    let text = merged(&otio);
    assert!(!text.contains("panicked"), "{text}");
    assert_eq!(otio.status.code(), Some(0), "{text}");
    assert_loads_on(&s, "absurd fps OTIO import", "otio-fps.json", &text);
    let shown: Value =
        serde_json::from_str(&s.ok_on("otio-fps.json", &["show", "--json"])).expect("show json");
    assert_eq!(shown["sequences"][0]["fps"], "9223372036854775807/86400");
    let paths: Vec<&str> = shown["media"]
        .as_array()
        .expect("media")
        .iter()
        .filter_map(|media| media["path"].as_str())
        .collect();
    for name in ["red.mp4", "green.mp4", "blue.mp4"] {
        assert!(
            paths.iter().any(|path| path.ends_with(name)),
            "{name} missing from imported project: {paths:?}"
        );
    }

    // ATEM refuses the extreme rate while deriving frame times.
    let atem = s.run_on(
        "atem-fps.json",
        &[
            "import-atem",
            "one.jsonl",
            "--media",
            ".",
            "--fps",
            "9223372036854775807/86400",
            "--force",
        ],
    );
    let text = merged(&atem);
    assert!(!text.contains("panicked"), "{text}");
    assert_eq!(atem.status.code(), Some(1), "{text}");
    let lower = text.to_ascii_lowercase();
    assert!(
        ["frame", "rate", "fps"]
            .iter()
            .any(|word| lower.contains(word)),
        "refusal must name the frame rate: {text}"
    );
    if s.file("atem-fps.json").exists() {
        assert_loads_on(&s, "absurd fps ATEM refusal", "atem-fps.json", &text);
    }

    // `frames` refuses before rendering an absurd number of frames.
    let out = s.run(&[
        "frames",
        "--asset",
        "1",
        "--duration",
        "0.1",
        "--fps",
        "9223372036854775807/86400",
        "--width",
        "8",
        "--height",
        "6",
        "--out",
        "frout",
    ]);
    let text = merged(&out);
    assert!(!text.contains("panicked"), "{text}");
    assert_eq!(out.status.code(), Some(1), "{text}");
    let lower = text.to_ascii_lowercase();
    assert!(lower.contains("frames would be written"), "{text}");
    assert!(
        lower.contains("limit 1000") && lower.contains("fps"),
        "{text}"
    );
    assert!(!s.file("frout").exists(), "refused frames wrote {text}");
    s.assert_loads("absurd fps frames", &text);
}

#[test]
fn non_utf8_still_and_default_paths_refuse() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;
    let s = Sandbox::new();
    s.base();
    let still = OsStr::from_bytes(b"st-\xff.png");
    let out = s.run_os(&[
        OsStr::new("still"),
        OsStr::new("--at"),
        OsStr::new("0"),
        OsStr::new("--out"),
        still,
    ]);
    let text = merged(&out);
    assert!(!text.contains("panicked"), "{text}");
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("UTF-8"), "{text}");

    let default = OsStr::from_bytes(b"out-\xff.json");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(s.path())
        .arg("default")
        .arg(default)
        .output()
        .expect("spawn nile");
    let text = merged(&out);
    assert!(!text.contains("panicked"), "{text}");
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("UTF-8"), "{text}");
}

#[cfg(unix)]
#[test]
fn non_utf8_trim_input_path_refuses_before_probing() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;

    let s = Sandbox::new();
    s.base();
    let bad_in = OsStr::from_bytes(b"in-\xff.mp4");
    let out = s.run_os(&[
        OsStr::new("trim"),
        bad_in,
        OsStr::new("--in"),
        OsStr::new("0"),
        OsStr::new("--out"),
        OsStr::new("1"),
        OsStr::new("-o"),
        OsStr::new("out.mp4"),
    ]);
    let text = merged(&out);
    assert!(!text.contains("panicked"), "{text}");
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(
        text.contains("trim input/output paths must be valid UTF-8 for ffmpeg"),
        "{text}"
    );
    assert!(!s.file("out.mp4").exists(), "a refused trim wrote output");
}

#[test]
fn delete_by_id_after_split_differs_from_index() {
    let s = Sandbox::new();
    s.hostile_base();
    s.ok(&["split", "--at", "1"]);
    let project: Value = serde_json::from_str(&s.read(P)).expect("project");
    let ids = |project: &Value| -> Vec<u64> {
        project["sequences"][0]["timeline"]["tracks"][0]["segments"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|s| s.get("Clip").and_then(|c| c["id"].as_u64()))
            .collect()
    };
    let after_split = ids(&project);
    assert_eq!(after_split.len(), 3, "{project}");
    let fresh = *after_split.iter().find(|&&id| id != 1 && id != 2).unwrap();
    s.ok(&["delete", "--clip", &fresh.to_string()]);
    let project: Value = serde_json::from_str(&s.read(P)).expect("project");
    assert_eq!(ids(&project), vec![1, 2], "deleted the split clip, kept #2");
}

#[test]
fn atem_source_index_max_plus_one_refuses() {
    let s = Sandbox::new();
    s.base();
    s.write(
        "idx.jsonl",
        "{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"videoMode\":\"1080p24\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"CAM 1 01.mp4\",\"startTimecode\":\"00:00:00:00\"}]}\n{\"sources\":[{\"_index_\":4294967295,\"name\":\"x\"},{\"name\":\"y\"}]}\n",
    );
    let out = s.run_on(
        "idx-out.json",
        &["import-atem", "idx.jsonl", "--media", ".", "--force"],
    );
    let text = merged(&out);
    assert!(!text.contains("panicked"), "{text}");
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.to_ascii_lowercase().contains("overflow"), "{text}");
}

#[test]
fn atem_extreme_fps_header_compare_refuses() {
    let s = Sandbox::new();
    s.base();
    s.write(
        "fps-hdr.jsonl",
        "{\"version\":1,\"masterTimecode\":\"00:00:01:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"CAM 1 01.mp4\",\"startTimecode\":\"00:00:01:00\"}]}\n{\"version\":1,\"masterTimecode\":\"00:00:01:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"CAM 1 01.mp4\",\"startTimecode\":\"00:00:01:00\"}]}\n{\"masterTimecode\":\"00:00:01:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":false}]}\n",
    );
    let out = s.run_on(
        "fps-hdr-out.json",
        &[
            "import-atem",
            "fps-hdr.jsonl",
            "--media",
            ".",
            "--fps",
            "9223372036854775807/1",
            "--force",
        ],
    );
    let text = merged(&out);
    assert!(!text.contains("panicked"), "{text}");
    assert_ne!(out.status.code(), Some(101), "{text}");
    if s.file("fps-hdr-out.json").exists() {
        assert_loads_on(&s, "atem header compare", "fps-hdr-out.json", &text);
    }
}

#[test]
fn atem_dve_key_index_max_refuses() {
    let s = Sandbox::new();
    s.base();
    std::fs::copy(s.file("red.mp4"), s.file("CAM 1 01.mp4")).unwrap();
    s.write(
        "key.jsonl",
        "{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"videoMode\":\"1080p24\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true,\"upstreamKeys\":[{\"_index_\":4294967295,\"keyType\":\"Luma\",\"onAir\":true}]}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"CAM 1 01.mp4\",\"startTimecode\":\"00:00:00:00\"}]}\n{\"masterTimecode\":\"00:00:01:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true,\"upstreamKeys\":[{\"_index_\":4294967295,\"onAir\":false}]}]}\n{\"masterTimecode\":\"00:00:02:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":false}]}\n",
    );
    let out = s.run_on(
        "key-out.json",
        &["import-atem", "key.jsonl", "--media", ".", "--force"],
    );
    let text = merged(&out);
    assert!(!text.contains("panicked"), "{text}");
    assert_ne!(out.status.code(), Some(101), "{text}");
    if s.file("key-out.json").exists() {
        assert_loads_on(&s, "atem dve key max", "key-out.json", &text);
    }
}

#[test]
fn expectation_tolerance_overflow_refuses() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["import", "red.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "0.5"]);
    s.ok(&["export", "-o", "tol.mp4"]);
    s.ok(&[
        "annotation",
        "add",
        "--expect",
        "cam",
        "--asset",
        "1",
        "--timeline",
        "--at",
        "0.2",
        "--to",
        "0.4",
        "--tolerance-frames",
        "9223372036854775807",
    ]);
    let out = s.run(&["annotation", "check", "--report", "tol.mp4"]);
    let text = merged(&out);
    assert!(!text.contains("panicked"), "{text}");
    assert_ne!(out.status.code(), Some(101), "{text}");
    assert!(
        text.to_ascii_lowercase().contains("tolerance"),
        "check should refuse the overflowing tolerance: {text}"
    );
}

#[test]
fn huge_text_and_adjustment_durations_refuse() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["import", "red.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "0.5"]);
    s.ok(&[
        "annotation",
        "add",
        "--expect",
        "cam",
        "--asset",
        "1",
        "--timeline",
        "--at",
        "0.2",
        "--to",
        "0.4",
    ]);
    for argv in [
        &[
            "text",
            "add",
            "hi",
            "--at",
            "0",
            "--dur",
            "9223372036854775807",
        ][..],
        &[
            "adjustment",
            "add",
            "--at",
            "0",
            "--dur",
            "9223372036854775807",
        ][..],
    ] {
        let out = s.run(argv);
        let text = merged(&out);
        assert!(!text.contains("panicked"), "{argv:?}: {text}");
        assert_eq!(out.status.code(), Some(1), "{argv:?}: {text}");
        s.assert_loads("huge text/adjustment duration", &text);
    }
}

#[test]
fn atem_extreme_fps_clip_span_refuses() {
    let s = Sandbox::new();
    s.base();
    std::fs::copy(s.file("red.mp4"), s.file("CAM 1 01.mp4")).unwrap();
    s.write(
        "big.jsonl",
        "{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"CAM 1 01.mp4\",\"startTimecode\":\"00:00:00:00\"},{\"_index_\":1,\"name\":\"Camera 2\",\"file\":\"CAM 1 01.mp4\",\"startTimecode\":\"00:00:00:00\"}]}\n{\"masterTimecode\":\"00:00:00:2000000000\",\"mixEffectBlocks\":[{\"source\":1,\"onAir\":true}]}\n{\"masterTimecode\":\"00:00:00:3500000000\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}]}\n{\"masterTimecode\":\"00:00:00:4000000000\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":false}]}\n",
    );
    let out = s.run_on(
        "big-out.json",
        &[
            "import-atem",
            "big.jsonl",
            "--media",
            ".",
            "--fps",
            "1/3000000000",
            "--force",
        ],
    );
    let text = merged(&out);
    assert!(!text.contains("panicked"), "{text}");
    assert_ne!(out.status.code(), Some(101), "{text}");
    if s.file("big-out.json").exists() {
        assert_loads_on(&s, "atem extreme fps clip span", "big-out.json", &text);
    }
}
