//! Behaviour: `nile detect-edits` warns about ignored streams and snaps
//! appended cuts to the project's grid.

mod common;

use std::process::Command;

use common::*;

fn ffmpeg(s: &Sandbox, args: &[&str]) {
    let out = Command::new("ffmpeg")
        .current_dir(s.path())
        .arg("-y")
        .arg("-v")
        .arg("error")
        .args(args)
        .output()
        .expect("spawn ffmpeg");
    assert!(
        out.status.success(),
        "ffmpeg {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn detect_edits_warns_about_extra_video_streams() {
    let s = Sandbox::new();
    ffmpeg(
        &s,
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=160x120:r=30:d=1",
            "-f",
            "lavfi",
            "-i",
            "color=c=green:s=160x120:r=30:d=1",
            "-map",
            "0:v",
            "-map",
            "1:v",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "two.mov",
        ],
    );
    let out = s.run(&["detect-edits", "two.mov", "--min-shot", "0.1"]);
    let text = merged(&out);
    assert!(out.status.success(), "{text}");
    assert!(
        text.contains("1 extra video stream(s) ignored"),
        "the extra stream must be warned, not silent: {text}"
    );
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let clips = project["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s.get("Clip").is_some())
        .count();
    assert!(clips >= 1, "the first stream was reconstructed: {project}");
}

#[test]
fn detect_edits_append_snaps_to_the_project_grid() {
    let s = Sandbox::new();
    s.local_base();
    // 31 frames red then 30 frames green at 60000/1001: the cut at 31/59.94 s
    // is not on the project's 30 fps grid.
    ffmpeg(
        &s,
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=160x120:r=60000/1001",
            "-f",
            "lavfi",
            "-i",
            "color=c=green:s=160x120:r=60000/1001",
            "-filter_complex",
            "[0:v]trim=end_frame=31,setpts=PTS-STARTPTS[a];\
             [1:v]trim=end_frame=30,setpts=PTS-STARTPTS[b];\
             [a][b]concat=n=2:v=1:a=0[out]",
            "-map",
            "[out]",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "cut.mp4",
        ],
    );
    let out = s.run(&[
        "detect-edits",
        "cut.mp4",
        "--append",
        "--min-shot",
        "0.1",
        "--no-gaps",
    ]);
    let text = merged(&out);
    assert!(out.status.success(), "{text}");
    assert!(
        text.contains("snapping cuts to the project grid 30/1 fps"),
        "append must snap to the project grid: {text}"
    );
    assert!(
        text.lines()
            .any(|line| line.trim_end().ends_with("gap(s) @ 30")),
        "append summary reports the project grid, not the source: {text}"
    );
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let clips = project["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s.get("Clip").is_some())
        .count();
    assert!(clips >= 4, "base clips plus detected shots: {project}");
}

#[test]
fn detect_edits_append_refuses_a_conflicting_fps() {
    let s = Sandbox::new();
    s.local_base();
    let out = s.run(&["detect-edits", "red.mp4", "--append", "--fps", "60"]);
    let text = merged(&out);
    assert!(!out.status.success(), "{text}");
    assert!(
        text.contains("--append keeps the project's frame rate (30/1)"),
        "conflicting --fps is refused like other imports: {text}"
    );
}

// APFS rejects invalid-UTF-8 filenames (`EILSEQ`), so the fixture rename
// cannot run on macOS; Linux/other Unix filesystems keep the coverage.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn detect_edits_non_utf8_path_lists_but_refuses_rebuild() {
    use std::ffi::{OsStr, OsString};
    use std::os::unix::ffi::OsStringExt;
    let s = Sandbox::new();
    let raw = OsString::from_vec(b"clip-\xff.mp4".to_vec());
    let path = s.path().join(&raw);
    std::fs::rename(s.path().join("red.mp4"), &path).unwrap();
    let out = s.run_os(&[
        OsStr::new("detect-edits"),
        path.as_os_str(),
        OsStr::new("--list"),
    ]);
    assert!(
        out.status.success(),
        "--list keeps raw bytes: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = s.run_os(&[
        OsStr::new("detect-edits"),
        path.as_os_str(),
        OsStr::new("--fps"),
        OsStr::new("30"),
    ]);
    assert!(!out.status.success(), "a rebuild must refuse the path");
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(text.contains("not valid UTF-8"), "{text}");
    assert!(!s.file(P).exists(), "no project file was written");
}

#[test]
fn detect_track_requires_append_and_force_conflicts_with_append() {
    let s = Sandbox::new();
    let out = s.run(&["detect-edits", "red.mp4", "--track", "2", "--fps", "30"]);
    let text = merged(&out);
    assert!(!out.status.success(), "{text}");
    assert!(text.contains("--append"), "{text}");
    let out = s.run(&[
        "detect-edits",
        "red.mp4",
        "--append",
        "--force",
        "--fps",
        "30",
    ]);
    let text = merged(&out);
    assert!(!out.status.success(), "{text}");
    assert!(text.contains("cannot be used with"), "{text}");
}

#[cfg(unix)]
#[test]
fn detect_edits_refuses_a_dangling_project_symlink() {
    let s = Sandbox::new();
    std::os::unix::fs::symlink("missing.json", s.file("dangling.json")).unwrap();
    let out = s.run_on("dangling.json", &["detect-edits", "red.mp4", "--fps", "30"]);
    let text = merged(&out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(!text.contains("panicked"), "{text}");
    assert!(text.contains("already exists"), "{text}");
    assert!(
        std::fs::symlink_metadata(s.file("dangling.json"))
            .unwrap()
            .file_type()
            .is_symlink(),
        "the dangling symlink must not be replaced"
    );
    assert!(!s.file("missing.json").exists());
}
