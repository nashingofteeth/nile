//! `nile export-otio`: timecode, symlink and path metadata round-trips.

use nle_store::prelude::*;
mod common;

use std::process::Command;

use common::Sandbox;
use nle_core::{Project, Seconds};
use serde_json::Value;

#[test]
fn export_otio_offsets_ranges_by_the_media_start_timecode() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    let media = s.file("tc.mp4");
    let status = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=160x120:rate=24:duration=2",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-timecode",
            "11:26:19:20",
        ])
        .arg(&media)
        .status()
        .expect("spawn ffmpeg");
    assert!(status.success(), "generate timecoded media");
    s.ok(&["import", "tc.mp4"]);
    s.ok(&["add", "tc.mp4", "--in", "1", "--out", "2"]);
    s.ok(&["export-otio", "out.otio"]);
    let doc: Value = serde_json::from_str(&s.read("out.otio")).expect("exported OTIO is JSON");
    // 11:26:19:20 at 24 fps is frame 988316; the clip starts 1 s (24 frames)
    // into the media and is 1 s long.
    let clip = &doc["tracks"]["children"][0]["children"][0];
    assert_eq!(clip["source_range"]["start_time"]["value"], 988_340);
    assert_eq!(clip["source_range"]["duration"]["value"], 24);
    let available = &clip["media_references"]["DEFAULT_MEDIA"]["available_range"];
    assert_eq!(available["start_time"]["value"], 988_316);
}

#[test]
fn export_otio_offsets_audio_by_bwf_time_reference() {
    let s = Sandbox::new();
    s.base();
    let wav = s.file("mic.wav");
    let status = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=1",
            "-ar",
            "48000",
            "-c:a",
            "pcm_s16le",
            "-write_bext",
            "1",
            "-metadata",
            "time_reference=1976632000",
        ])
        .arg(&wav)
        .status()
        .expect("spawn ffmpeg");
    assert!(status.success(), "generate BWF WAV");
    s.ok(&["import", "mic.wav"]);
    s.ok(&["track", "add", "audio"]);
    s.ok(&[
        "add", "mic.wav", "--track", "2", "--at", "0", "--in", "0", "--out", "1",
    ]);
    s.ok(&["export-otio", "out.otio"]);
    let doc: Value = serde_json::from_str(&s.read("out.otio")).expect("exported OTIO is JSON");
    let audio = doc["tracks"]["children"]
        .as_array()
        .unwrap()
        .iter()
        .find(|track| track["kind"] == "Audio")
        .expect("audio track");
    let clip = &audio["children"][0];
    // 1,976,632,000 samples / 48,000 Hz = 41,179.8333 s = 1,235,395
    // frames at the 30 fps sequence rate.
    assert_eq!(clip["source_range"]["start_time"]["value"], 1_235_395);
    assert_eq!(clip["source_range"]["duration"]["value"], 30);
    let available = &clip["media_references"]["DEFAULT_MEDIA"]["available_range"];
    assert_eq!(available["start_time"]["value"], 1_235_395);
}

#[test]
fn export_otio_warns_and_uses_zero_origin_for_missing_timecode_media() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    let media = s.file("tc.mp4");
    let status = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=160x120:rate=24:duration=2",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-timecode",
            "11:26:19:20",
        ])
        .arg(&media)
        .status()
        .expect("spawn ffmpeg");
    assert!(status.success(), "generate timecoded media");
    s.ok(&["import", "tc.mp4"]);
    s.ok(&["add", "tc.mp4", "--in", "1", "--out", "2"]);
    std::fs::rename(&media, s.file("moved.mp4")).unwrap();
    let out = s.run(&["export-otio", "out.otio"]);
    assert!(
        out.status.success(),
        "export should still write offline media: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("start timecode unavailable"),
        "probe failure is warned: {stderr}"
    );
    let doc: Value = serde_json::from_str(&s.read("out.otio")).expect("exported OTIO is JSON");
    let clip = &doc["tracks"]["children"][0]["children"][0];
    assert_eq!(clip["source_range"]["start_time"]["value"], 24);
    assert_eq!(
        clip["media_references"]["DEFAULT_MEDIA"]["available_range"]["start_time"]["value"],
        0
    );
}

#[cfg(unix)]
#[test]
fn export_otio_follows_a_dangling_symlink() {
    use std::os::unix::fs::symlink;
    let s = Sandbox::new();
    s.base();
    let link = s.file("dangling.otio");
    let target = s.file("missing.tgt");
    symlink("missing.tgt", &link).unwrap();
    s.ok(&["export-otio", "dangling.otio"]);
    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink(),
        "a dangling symlink survives and its target is created"
    );
    assert!(target.exists(), "the link target was written");
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&target).unwrap()).unwrap();
    assert_eq!(doc["OTIO_SCHEMA"], "Timeline.1");
}

#[cfg(unix)]
#[test]
fn export_otio_writes_through_a_symlink_and_preserves_mode() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let s = Sandbox::new();
    s.base();
    let target = s.file("target.otio");
    std::fs::write(&target, "old").unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o640)).unwrap();
    let link = s.file("out.otio");
    symlink("target.otio", &link).unwrap();
    s.ok(&["export-otio", "out.otio"]);
    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink(),
        "the symlink survives the atomic write"
    );
    let mode = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o640, "existing file mode is preserved");
    let text = std::fs::read_to_string(&target).unwrap();
    assert!(text.contains("\"OTIO_SCHEMA\": \"Timeline.1\""), "{text}");
    s.ok(&["export-otio", "new.otio"]);
    let mode = std::fs::metadata(s.file("new.otio"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o600, 0o600, "new file is owner read/write");
}

#[test]
fn export_otio_resolves_relative_assets_against_the_real_project_dir() {
    let root = tempfile::tempdir().expect("temp dir");
    let sub = root.path().join("sub dir");
    std::fs::create_dir_all(&sub).unwrap();
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (asset, _) = p
        .add_asset(
            "media/clip.mp4".into(),
            nle_core::testing::Probe::new().duration("4").build(),
        )
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![nle_core::timeline::Segment::Clip(
        nle_core::Clip::new(1, asset, Seconds::from_integer(0), Seconds::from_integer(1)),
    )];
    p.save(&sub.join("nile.json")).expect("save");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(root.path())
        .args([
            "--project",
            "sub dir/../sub dir/nile.json",
            "export-otio",
            "-",
        ])
        .output()
        .expect("spawn nile");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc: Value = serde_json::from_slice(&out.stdout).expect("OTIO JSON");
    let url = doc["tracks"]["children"][0]["children"][0]["media_references"]["DEFAULT_MEDIA"]
        ["target_url"]
        .as_str()
        .unwrap();
    assert!(url.starts_with("file:///"), "{url}");
    assert!(!url.contains(".."), "path is normalized: {url}");
    assert!(url.ends_with("/sub dir/media/clip.mp4"), "{url}");
}
