//! Hostile edge coverage added by the 2026-12-30 audit triage (S13).

mod common;

use common::*;
use serde_json::Value;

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
fn zero_byte_media_detect_and_edl_refuse() {
    let s = Sandbox::new();
    s.base();
    std::fs::write(s.file("empty.mp4"), b"").unwrap();
    s.write(
        "empty.edl",
        "TITLE: empty\nFCM: NON-DROP FRAME\n\n\
         001  AX  V  C  00:00:00:00 00:00:01:00 01:00:00:00 01:00:01:00\n\
         * FROM CLIP NAME: empty.mp4\n",
    );
    for argv in [
        &["detect-edits", "empty.mp4", "--force", "--fps", "30"][..],
        &["import-edl", "empty.edl", "--media", ".", "--force"][..],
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
    for argv in [
        &[
            "import-otio",
            "one.otio",
            "--fps",
            "9223372036854775807/86400",
            "--force",
        ][..],
        &[
            "import-atem",
            "one.jsonl",
            "--media",
            ".",
            "--fps",
            "9223372036854775807/86400",
            "--force",
        ][..],
    ] {
        let out = s.run_on("fps.json", argv);
        let text = merged(&out);
        assert!(!text.contains("panicked"), "{argv:?}: {text}");
        assert!(matches!(out.status.code(), Some(0 | 1)), "{argv:?}: {text}");
        if s.file("fps.json").exists() {
            let _ = s.insist("absurd fps import", "fps.json", &["show", "--json"]);
        }
    }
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
    assert!(matches!(out.status.code(), Some(0 | 1)), "{text}");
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
