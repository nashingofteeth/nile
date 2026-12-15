//! Behaviour: `nile still` exports one composite timeline frame as an image.

mod common;

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::symlink;
use std::process::{Command, Stdio};

use common::*;

fn near(got: [u8; 3], want: [u8; 3]) -> bool {
    got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 2)
}

fn image_px_at(s: &Sandbox, file: &str, x: u32, y: u32) -> [u8; 3] {
    let (x, y) = (x & !1, y & !1);
    let out = Command::new("ffmpeg")
        .current_dir(s.path())
        .args(["-v", "error", "-i", file, "-vf"])
        .arg(format!("crop=2:2:{x}:{y}"))
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .expect("spawn ffmpeg");
    assert!(
        out.status.success(),
        "decode {file}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stdout.len() >= 3, "no pixel in {file}");
    [out.stdout[0], out.stdout[1], out.stdout[2]]
}

fn image_px(s: &Sandbox, file: &str) -> [u8; 3] {
    image_px_at(s, file, 0, 0)
}

/// A time-varying test pattern at an arbitrary rational rate, so a wrong
/// source frame shows different pixels instead of the same solid colour.
fn testsrc_media(s: &Sandbox, name: &str, rate: &str) {
    let out = Command::new("ffmpeg")
        .current_dir(s.path())
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            &format!("testsrc2=size=320x240:rate={rate}:duration=2.2"),
            "-c:v",
            "libx264",
            "-preset",
            "fast",
            "-crf",
            "18",
            "-pix_fmt",
            "yuv420p",
            "-an",
            name,
        ])
        .output()
        .expect("spawn ffmpeg");
    assert!(
        out.status.success(),
        "testsrc2 generation failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn assert_still_matches_export(
    s: &Sandbox,
    still: &str,
    export: &str,
    frame: i64,
    points: &[(u32, u32)],
) {
    for &(x, y) in points {
        let got = image_px_at(s, still, x, y);
        let want = pixel_at(s, export, frame, x, y);
        assert!(
            got.iter()
                .zip(want)
                .all(|(still, export)| still.abs_diff(export) <= 8),
            "still {got:?} != export frame {frame} at ({x},{y}) {want:?}"
        );
    }
}

#[test]
fn still_quantizes_time_writes_metadata_and_pixels() {
    let s = Sandbox::new();
    s.base();

    let json = s.ok(&["still", "--at", "0.5", "--out", "frame.png", "--json"]);
    let meta: serde_json::Value = serde_json::from_str(&json).expect("json metadata");
    assert_eq!(meta["sequence"], 1);
    assert_eq!(meta["timeline_frame"], 15, "0.5 s on the 30 fps grid");
    assert_eq!(meta["timeline_time"], "1/2", "exact rational time");
    assert_eq!(meta["output"], "frame.png");
    assert_eq!(meta["width"], 320);
    assert_eq!(meta["height"], 240);

    let png = fs::read(s.file("frame.png")).expect("png");
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "a real PNG");
    assert!(
        near(image_px(&s, "frame.png"), RED),
        "the red clip at 0.5 s"
    );

    // Between frames: 1.75 s * 30 = 52.5 -> frame 52 (26/15 s), not rounded.
    let mid = s.ok(&["still", "--at", "1.75", "--out", "mid.png", "--json"]);
    let meta: serde_json::Value = serde_json::from_str(&mid).expect("json metadata");
    assert_eq!(meta["timeline_frame"], 52);
    assert_eq!(meta["timeline_time"], "26/15");

    // The same grammar accepts a colon timecode.
    let tc = s.ok(&["still", "--at", "00:00:04.5", "--out", "late.png", "--json"]);
    let meta: serde_json::Value = serde_json::from_str(&tc).expect("json metadata");
    assert_eq!(meta["timeline_frame"], 135);
    assert!(
        near(image_px(&s, "late.png"), BLUE),
        "the blue clip at 4.5 s"
    );
}

#[test]
fn still_renders_the_top_layer_and_muted_tracks_drop_out() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4", "green.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "4"]);
    s.ok(&["track", "add", "video"]);
    s.ok(&[
        "add",
        "green.mp4",
        "--track",
        "2",
        "--at",
        "1",
        "--in",
        "0",
        "--out",
        "2",
    ]);

    s.ok(&["still", "--at", "2", "--out", "top.png"]);
    assert!(
        near(image_px(&s, "top.png"), GREEN),
        "the overlay is on top"
    );
    s.ok(&["still", "--at", "0.5", "--out", "base.png"]);
    assert!(
        near(image_px(&s, "base.png"), RED),
        "the base shows through the overlay's gap"
    );

    s.ok(&["track", "mute", "2"]);
    s.ok(&["still", "--at", "2", "--out", "muted.png"]);
    assert!(
        near(image_px(&s, "muted.png"), RED),
        "a muted overlay reveals the base"
    );
}

#[test]
fn still_inside_a_dissolve_is_a_blended_frame() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["transition", "--at", "2", "--frames", "15"]);
    let json = s.ok(&["still", "--at", "1.75", "--out", "blend.png", "--json"]);
    let meta: serde_json::Value = serde_json::from_str(&json).expect("json metadata");
    assert_eq!(meta["timeline_frame"], 52);

    let px = image_px(&s, "blend.png");
    assert!(!near(px, RED), "the dissolve is not pure red: {px:?}");
    assert!(!near(px, GREEN), "the dissolve is not pure green: {px:?}");
    assert!(!near(px, BLACK), "the dissolve is not black: {px:?}");
    assert!(
        px[0] > 30 && px[1] > 20,
        "red and green both contribute: {px:?}"
    );

    // Same frame index in the exported programme (52 = 26/15 s at 30 fps);
    // the lossy encode may move each channel a little.
    s.export("blend.mp4");
    let exported = pixel_at(&s, "blend.mp4", 52, 0, 0);
    assert!(
        px.iter()
            .zip(exported)
            .all(|(still, export)| still.abs_diff(export) <= 16),
        "still {px:?} matches export frame 52 {exported:?}"
    );
}

#[test]
fn still_refuses_out_of_range_and_writes_black_in_a_gap() {
    let s = Sandbox::new();
    s.hostile_base(); // red 0–3, gap 3–4, blue 4–7

    s.ok(&["still", "--at", "3.5", "--out", "gap.png"]);
    assert!(near(image_px(&s, "gap.png"), BLACK), "a gap is black");

    let late = s.err(&["still", "--at", "7", "--out", "late.png"]);
    assert!(late.contains("timeline end"), "{late}");
    assert!(!s.file("late.png").exists(), "refusal writes no image");

    let early = s.err(&["still", "--at", "-1", "--out", "early.png"]);
    assert!(early.contains("before the timeline start"), "{early}");
    assert!(!s.file("early.png").exists(), "refusal writes no image");
}

#[test]
fn still_formats_by_extension_and_replaces_atomically() {
    let s = Sandbox::new();
    s.base();
    for (name, magic) in [
        ("a.png", &b"\x89PNG"[..]),
        ("a.jpg", &b"\xff\xd8"[..]),
        ("a.ppm", &b"P6"[..]),
    ] {
        s.ok(&["still", "--at", "0.5", "--out", name]);
        let bytes = fs::read(s.file(name)).expect("image");
        assert_eq!(&bytes[..magic.len()], magic, "{name} format");
    }

    // A symlink target is replaced as a directory entry; the outside file
    // stays untouched instead of being written through.
    fs::write(s.file("outside.bin"), b"keep").expect("sentinel");
    symlink(s.file("outside.bin"), s.file("link.png")).expect("symlink");
    s.ok(&["still", "--at", "0.5", "--out", "link.png"]);
    assert!(
        !fs::symlink_metadata(s.file("link.png"))
            .expect("link metadata")
            .file_type()
            .is_symlink(),
        "the symlink is replaced by a real image"
    );
    assert_eq!(fs::read(s.file("outside.bin")).expect("sentinel"), b"keep");

    // An unknown extension is an ffmpeg failure, not a panic or a partial file.
    let err = s.err(&["still", "--at", "0.5", "--out", "bad.unknown"]);
    assert!(
        !err.contains("panicked") && err.contains("ffmpeg"),
        "a typed ffmpeg refusal:\n{err}"
    );
    assert!(
        !s.file("bad.unknown").exists(),
        "no failed image left behind"
    );

    // A failed rename leaves no temp image and no truncated output.
    fs::create_dir(s.file("target.png")).expect("target dir");
    let err = s.err(&["still", "--at", "0.5", "--out", "target.png"]);
    assert!(err.contains("replacing"), "{err}");
    assert!(
        s.file("target.png").is_dir(),
        "the existing directory survives"
    );
    let leftovers: Vec<String> = fs::read_dir(s.path())
        .expect("sandbox")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".tmp") || name.starts_with(".nile-image-"))
        .collect();
    assert!(leftovers.is_empty(), "no temp files left: {leftovers:?}");
}

#[test]
fn still_refuses_a_non_utf8_output_path_without_artifacts() {
    let s = Sandbox::new();
    s.base();
    let name = OsString::from_vec(b"frame\xff.png".to_vec());
    let out = s.run_os(&[
        OsStr::new("still"),
        OsStr::new("--at"),
        OsStr::new("0.5"),
        OsStr::new("--out"),
        name.as_os_str(),
    ]);
    let text = merged(&out);
    assert!(
        !out.status.success(),
        "non-UTF-8 --out must refuse:\n{text}"
    );
    assert!(text.contains("not valid UTF-8"), "typed refusal:\n{text}");
    assert!(!text.contains("panicked"), "no panic:\n{text}");
    let leftovers: Vec<String> = fs::read_dir(s.path())
        .expect("sandbox")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("frame") || name.starts_with(".nile-image-"))
        .collect();
    assert!(leftovers.is_empty(), "no image or temp left: {leftovers:?}");
}

#[test]
fn still_does_not_follow_a_planted_temp_symlink() {
    let s = Sandbox::new();
    s.base();
    fs::write(s.file("outside.txt"), b"keep").expect("sentinel");
    let mut child = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(s.path())
        .args(["--project", P, "still", "--at", "0.5", "--out", "frame.png"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn nile");
    // The old predictable sibling temp name; a planted symlink there must
    // not be followed or renamed onto the output.
    let planted = format!(".frame.png.{}.0.tmp.png", child.id());
    let _ = symlink(s.file("outside.txt"), s.file(&planted));
    assert!(child.wait().expect("wait").success(), "still succeeds");
    assert_eq!(
        fs::read(s.file("outside.txt")).expect("sentinel"),
        b"keep",
        "the planted symlink target is untouched"
    );
    assert!(
        !fs::symlink_metadata(s.file("frame.png"))
            .expect("output metadata")
            .file_type()
            .is_symlink(),
        "the output is a real image, not the planted link"
    );
    assert!(
        near(image_px(&s, "frame.png"), RED),
        "the output has the frame"
    );
}

#[test]
fn still_matches_export_for_a_speed_effect_crop_clip() {
    let s = Sandbox::new();
    testsrc_ramp(&s, "ramp30.mp4", 30);
    s.ok(&["init", "--force"]);
    s.ok(&["import", "ramp30.mp4"]);
    s.ok(&["add", "ramp30.mp4", "--in", "0", "--out", "2"]);
    s.ok(&["speed", "1", "200"]); // 2 s source -> 1 s timeline at 2×
    s.ok(&[
        "effect",
        "eq",
        "--clip",
        "1",
        "--brightness",
        "0.05",
        "--contrast",
        "1.2",
    ]);
    s.ok(&["effect", "crop", "--clip", "1", "--x", "50", "--w", "50"]);

    let frame = 17;
    let at = format!("{frame}/30");
    let json = s.ok(&["still", "--at", &at, "--out", "still.png", "--json"]);
    let meta: serde_json::Value = serde_json::from_str(&json).expect("json metadata");
    assert_eq!(meta["timeline_frame"], frame);
    assert_eq!(meta["timeline_time"], "17/30");
    // The left half is masked; the right half carries the eq-graded pattern.
    assert!(near(image_px_at(&s, "still.png", 40, 120), BLACK));
    assert!(!near(image_px_at(&s, "still.png", 240, 120), BLACK));

    s.ok(&["export", "-o", "export.mp4", "--crf", "0"]);
    assert_eq!(s.frame_count("export.mp4"), 30, "1 s at 30 fps");
    assert_still_matches_export(
        &s,
        "still.png",
        "export.mp4",
        frame,
        &[(40, 40), (40, 200), (240, 40), (240, 120), (240, 200)],
    );
}

#[test]
fn still_matches_export_on_an_ntsc_sequence() {
    let s = Sandbox::new();
    testsrc_media(&s, "ramp_ntsc.mp4", "30000/1001");
    s.ok(&["init", "--force"]);
    s.ok(&[
        "sequence",
        "add",
        "NTSC",
        "--fps",
        "30000/1001",
        "--width",
        "320",
        "--height",
        "240",
    ]);
    s.ok(&["sequence", "use", "2"]);
    s.ok(&["import", "ramp_ntsc.mp4"]);
    s.ok(&["add", "ramp_ntsc.mp4", "--in", "0", "--out", "2"]);

    let frame = 47;
    let at = format!("{}/30000", frame * 1001);
    let json = s.ok(&["still", "--at", &at, "--out", "still.png", "--json"]);
    let meta: serde_json::Value = serde_json::from_str(&json).expect("json metadata");
    assert_eq!(meta["timeline_frame"], frame);
    assert_eq!(meta["timeline_time"], "47047/30000");

    s.ok(&["export", "-o", "export.mp4", "--crf", "0"]);
    assert_still_matches_export(
        &s,
        "still.png",
        "export.mp4",
        frame,
        &[(40, 40), (160, 120), (280, 200)],
    );
}

#[test]
fn still_sequence_selects_a_non_active_sequence_without_switching() {
    let s = Sandbox::new();
    s.base(); // sequence 1: 320x240
    s.ok(&[
        "sequence", "add", "Small", "--width", "160", "--height", "120", "--fps", "30/1",
    ]);
    s.ok(&["sequence", "use", "2"]);
    s.ok(&["add", "green.mp4", "--in", "0", "--out", "2"]);

    let json = s.ok(&[
        "still",
        "--at",
        "0.5",
        "--sequence",
        "1",
        "--out",
        "seq1.png",
        "--json",
    ]);
    let meta: serde_json::Value = serde_json::from_str(&json).expect("json metadata");
    assert_eq!(meta["sequence"], 1);
    assert_eq!(meta["width"], 320);
    assert_eq!(meta["height"], 240);
    assert!(near(image_px(&s, "seq1.png"), RED), "sequence 1's red clip");

    let json = s.ok(&["still", "--at", "0.5", "--out", "seq2.png", "--json"]);
    let meta: serde_json::Value = serde_json::from_str(&json).expect("json metadata");
    assert_eq!(meta["sequence"], 2);
    assert_eq!(meta["width"], 160);
    assert_eq!(meta["height"], 120);
    assert!(
        near(image_px(&s, "seq2.png"), GREEN),
        "sequence 2's green clip"
    );

    let list = s.ok(&["sequence", "ls"]);
    assert!(
        list.contains("* #2"),
        "still did not switch the active sequence: {list}"
    );
}
