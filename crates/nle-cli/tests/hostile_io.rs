//! The hostile I/O battery: bad media, truncated files, project/report
//! plumbing and non-UTF-8 argv must be refused cleanly, never panic.

use nle_store::prelude::*;
mod common;

use std::fs;
#[cfg(target_os = "linux")]
use std::process::Stdio;

use common::hostile::run;
use common::*;

#[test]
fn odd_media() {
    let s = Sandbox::new();
    s.write(
        "bad.edl",
        "TITLE: bad\nFCM: NON-DROP FRAME\n\n001 AX V C 00:00:00:00 nope\n",
    );
    s.write(
        "unknown.edl",
        "TITLE: unknown\nFCM: NON-DROP FRAME\n\n\
         001  AX  X  C  00:00:00:00 00:00:01:00 01:00:00:00 01:00:01:00\n",
    );
    s.write(
        "one.edl",
        "TITLE: one\nFCM: NON-DROP FRAME\n\n\
         001  AX  V  C  00:00:00:00 00:00:01:00 01:00:00:00 01:00:01:00\n\
         * FROM CLIP NAME: red.mp4\n",
    );
    // A two-second record gap after event 1: at an extreme (but accepted)
    // frame rate its frame count has no exact `Ratio<i64>` seconds.
    s.write(
        "gap.edl",
        "TITLE: gap\nFCM: NON-DROP FRAME\n\n\
         001  AX  V  C  00:00:00:00 00:00:01:00 01:00:00:00 01:00:01:00\n\
         * FROM CLIP NAME: red.mp4\n\
         002  AX  V  C  00:00:00:00 00:00:01:00 01:00:03:00 01:00:04:00\n\
         * FROM CLIP NAME: red.mp4\n",
    );
    // A 99-hour timecode: at an extreme (but accepted) frame rate its frame
    // count overflows i64 before the timeline is built.
    s.write(
        "long.edl",
        "TITLE: long\nFCM: NON-DROP FRAME\n\n\
         001  AX  V  C  99:00:00:00 99:00:01:00 99:00:00:00 99:00:01:00\n\
         * FROM CLIP NAME: red.mp4\n",
    );
    s.write("bad.otio", "not json");
    run(
        &s,
        &[
            (
                "add video-only onto an audio track",
                &[
                    &["track", "add", "audio"],
                    &[
                        "add",
                        "video_only.mp4",
                        "--track",
                        "2",
                        "--in",
                        "0",
                        "--out",
                        "1",
                    ],
                ],
            ),
            (
                "add audio-only onto a video track",
                &[&["add", "audio_only.m4a", "--in", "0", "--out", "1"]],
            ),
            (
                "add a 0.1 s file as 1 s",
                &[&["add", "tiny.mp4", "--in", "0", "--out", "1"]],
            ),
            ("add an empty file", &[&["add", "empty.mp4"]]),
            ("add a text file", &[&["add", "notmedia.txt"]]),
            ("add a directory", &[&["add", "."]]),
            (
                "add --in 5 --out 2",
                &[&["add", "red.mp4", "--in", "5", "--out", "2"]],
            ),
            (
                "add --out 99",
                &[&["add", "red.mp4", "--in", "0", "--out", "99"]],
            ),
            ("add --at -1", &[&["add", "red.mp4", "--at", "-1"]]),
            ("import a missing file", &[&["import", "nope.mp4"]]),
            ("import an empty file", &[&["import", "empty.mp4"]]),
            ("import a text file", &[&["import", "notmedia.txt"]]),
            ("import a directory", &[&["import", "."]]),
            (
                "detect-edits a missing file",
                &[&["detect-edits", "nope.mov", "--force"]],
            ),
            (
                "detect-edits an audio-only file",
                &[&["detect-edits", "audio_only.m4a", "--force"]],
            ),
            (
                "detect-edits at an unrepresentable frame rate",
                &[&[
                    "detect-edits",
                    "seven.mp4",
                    "--force",
                    "--fps",
                    "9223372036854775807/86400",
                ]],
            ),
            (
                "import-edl at an unrepresentable frame rate",
                &[&[
                    "import-edl",
                    "gap.edl",
                    "--media",
                    ".",
                    "--force",
                    "--fps",
                    "9223372036854775807/86400",
                ]],
            ),
            (
                "import-edl a 99-hour timecode at an unrepresentable frame rate",
                &[&[
                    "import-edl",
                    "long.edl",
                    "--media",
                    ".",
                    "--force",
                    "--fps",
                    "9223372036854775807/86400",
                ]],
            ),
            (
                "import-edl a 99-hour --src-offset at an unrepresentable frame rate",
                &[&[
                    "import-edl",
                    "one.edl",
                    "--media",
                    ".",
                    "--force",
                    "--fps",
                    "9223372036854775807/86400",
                    "--src-offset",
                    "99:00:00:00",
                ]],
            ),
            (
                "import-edl a missing file",
                &[&["import-edl", "nope.edl", "--media", ".", "--force"]],
            ),
            (
                "import-otio a missing file",
                &[&["import-otio", "nope.otio", "--force"]],
            ),
            (
                "import-edl a nameless group",
                &[&["import-edl", "nope.edl", "--media", ".", "--group", "=a,b"]],
            ),
            (
                "import-edl a one-part group",
                &[&["import-edl", "nope.edl", "--media", ".", "--group", "CAM=a"]],
            ),
            (
                "import-otio an empty group part",
                &[&["import-otio", "nope.otio", "--group", "CAM=a,,b"]],
            ),
            (
                "import-edl append a malformed EDL",
                &[&["import-edl", "bad.edl", "--media", ".", "--append"]],
            ),
            (
                "import-edl append an unknown channel",
                &[&["import-edl", "unknown.edl", "--media", ".", "--append"]],
            ),
            (
                "import-edl append --track 0",
                &[&[
                    "import-edl",
                    "one.edl",
                    "--media",
                    ".",
                    "--append",
                    "--track",
                    "0",
                ]],
            ),
            (
                "import-edl append a bad size",
                &[&[
                    "import-edl",
                    "one.edl",
                    "--media",
                    ".",
                    "--append",
                    "--size",
                    "0x0",
                ]],
            ),
            (
                "import-edl append and force",
                &[&[
                    "import-edl",
                    "unknown.edl",
                    "--media",
                    ".",
                    "--append",
                    "--force",
                ]],
            ),
            (
                "import-otio append malformed JSON",
                &[&["import-otio", "bad.otio", "--append"]],
            ),
            (
                "annotation add a missing asset",
                &[&["annotation", "add", "note", "--asset", "99", "--time", "0"]],
            ),
            (
                "annotation add a bad time",
                &[&[
                    "annotation",
                    "add",
                    "note",
                    "--asset",
                    "1",
                    "--time",
                    "nope",
                ]],
            ),
            (
                "annotation add two sources",
                &[&[
                    "annotation",
                    "add",
                    "note",
                    "--asset",
                    "1",
                    "--group",
                    "1",
                    "--time",
                    "0",
                ]],
            ),
            (
                "annotation add empty text",
                &[&["annotation", "add", "   ", "--asset", "1", "--time", "0"]],
            ),
            (
                "annotation add timeline without a position",
                &[&["annotation", "add", "pin", "--timeline"]],
            ),
            (
                "annotation add timeline on a gap",
                &[&["annotation", "add", "pin", "--timeline", "--at", "3.5"]],
            ),
            (
                "annotation add --to without --timeline",
                &[&["annotation", "add", "x", "--to", "5"]],
            ),
            (
                "annotation range ends before it starts",
                &[&[
                    "annotation",
                    "add",
                    "span",
                    "--timeline",
                    "--at",
                    "2",
                    "--to",
                    "1",
                ]],
            ),
            (
                "annotation range ends in a gap",
                &[&[
                    "annotation",
                    "add",
                    "span",
                    "--timeline",
                    "--at",
                    "1",
                    "--to",
                    "3.5",
                ]],
            ),
            (
                "annotation add timeline on a blend",
                &[
                    &["transition", "--at", "2"],
                    &["annotation", "add", "pin", "--timeline", "--at", "2"],
                ],
            ),
            (
                "annotation add timeline track 99",
                &[&[
                    "annotation",
                    "add",
                    "pin",
                    "--timeline",
                    "--at",
                    "1",
                    "--track",
                    "99",
                ]],
            ),
            (
                "annotation expect both asset and group",
                &[&[
                    "annotation",
                    "add",
                    "--expect",
                    "cam",
                    "--timeline",
                    "--at",
                    "1",
                    "--asset",
                    "1",
                    "--group",
                    "1",
                ]],
            ),
            (
                "annotation expect a flag from another check",
                &[&[
                    "annotation",
                    "add",
                    "--expect",
                    "cam",
                    "--timeline",
                    "--at",
                    "1",
                    "--asset",
                    "1",
                    "--black",
                ]],
            ),
            (
                "annotation expect an unknown check",
                &[&[
                    "annotation",
                    "add",
                    "--expect",
                    "nope",
                    "--timeline",
                    "--at",
                    "1",
                ]],
            ),
            (
                "annotation expect without --timeline",
                &[&[
                    "annotation",
                    "add",
                    "--expect",
                    "cam",
                    "--at",
                    "1",
                    "--asset",
                    "1",
                ]],
            ),
            (
                "annotation expect with text",
                &[&[
                    "annotation",
                    "add",
                    "note",
                    "--expect",
                    "cam",
                    "--timeline",
                    "--at",
                    "1",
                    "--asset",
                    "1",
                ]],
            ),
            (
                "annotation expect a negative tolerance",
                &[&[
                    "annotation",
                    "add",
                    "--expect",
                    "cam",
                    "--timeline",
                    "--at",
                    "1",
                    "--asset",
                    "1",
                    "--tolerance-frames",
                    "-1",
                ]],
            ),
            (
                "annotation expect a margin out of range",
                &[&[
                    "annotation",
                    "add",
                    "--expect",
                    "work-in-frame",
                    "--timeline",
                    "--at",
                    "1",
                    "--margin",
                    "99",
                ]],
            ),
            (
                "annotation expect on a gap",
                &[&[
                    "annotation",
                    "add",
                    "--expect",
                    "cam",
                    "--timeline",
                    "--at",
                    "3.5",
                    "--asset",
                    "1",
                ]],
            ),
            (
                "annotation check a missing report",
                &[&["annotation", "check", "--report", "nope.mp4"]],
            ),
            ("report a missing output", &[&["report", "nope.mp4"]]),
            ("annotation rm 99", &[&["annotation", "rm", "99"]]),
            ("annotation resolve 99", &[&["annotation", "resolve", "99"]]),
            (
                "annotation add then rm",
                &[
                    &["annotation", "add", "note", "--asset", "1", "--time", "0"],
                    &["annotation", "rm", "1"],
                ],
            ),
            (
                "trim --out past the file",
                &[&["trim", "red.mp4", "--in", "0", "--out", "99", "-o", "t.mp4"]],
            ),
            (
                "trim inverted",
                &[&["trim", "red.mp4", "--in", "3", "--out", "1", "-o", "t.mp4"]],
            ),
        ],
    );
}

/// A project saved while its media was valid can be reopened after that file
/// becomes 0 bytes (a truncated recording, a failed copy). Emptying the saved
/// path rather than repointing `media[0]` keeps the asset's identity, cache
/// and anchoring in play; `show` and `seek` still read the model, but render
/// and evidence commands (`export`, `still`, `frames`) must refuse and leave
/// no output — the add/import probe is not the only path to a zero-byte asset.
#[test]
fn a_saved_project_with_zero_byte_media_is_refused_cleanly() {
    let s = Sandbox::new();
    s.local_base(); // init + import red/green/blue + three clips
    fs::write(s.file("red.mp4"), b"").expect("truncate red.mp4");
    assert_eq!(
        fs::metadata(s.file("red.mp4")).expect("red.mp4").len(),
        0,
        "the saved asset is now 0 bytes"
    );

    for argv in [&["show"][..], &["seek", "1"][..]] {
        let out = s.run(argv);
        let text = merged(&out);
        assert!(!text.contains("panicked"), "{argv:?} panicked:\n{text}");
        assert_eq!(
            out.status.code(),
            Some(0),
            "{argv:?} still reads the model:\n{text}"
        );
    }

    for (argv, out) in [
        (&["export", "-o", "z.mp4"][..], "z.mp4"),
        (&["still", "--at", "0.5", "--out", "z.png"][..], "z.png"),
        (
            &["frames", "--asset", "1", "--out", "zframes"][..],
            "zframes",
        ),
    ] {
        let run = s.run(argv);
        let text = merged(&run);
        assert!(!text.contains("panicked"), "{argv:?} panicked:\n{text}");
        assert_eq!(
            run.status.code(),
            Some(1),
            "{argv:?} refuses zero-byte media:\n{text}"
        );
        assert!(!s.file(out).exists(), "{argv:?} left output {out}");
        s.assert_loads("zero-byte media", &text);
    }
}

#[test]
fn import_append_requires_an_existing_project() {
    let s = Sandbox::new();
    s.write(
        "e.edl",
        "TITLE: e\nFCM: NON-DROP FRAME\n\n\
         001  AX  V  C  00:00:00:00 00:00:01:00 01:00:00:00 01:00:01:00\n\
         * FROM CLIP NAME: red.mp4\n",
    );
    s.write(
        "e.otio",
        r#"{ "OTIO_SCHEMA": "Timeline.1", "tracks": { "OTIO_SCHEMA": "Stack.1", "children": [] } }"#,
    );
    for argv in [
        &["import-edl", "e.edl", "--media", ".", "--append"][..],
        &["import-otio", "e.otio", "--append"][..],
    ] {
        let out = s.run_on("missing.json", argv);
        let text = merged(&out);
        assert!(!text.contains("panicked"), "{argv:?}:\n{text}");
        assert_eq!(out.status.code(), Some(1), "{argv:?}:\n{text}");
        assert!(
            text.contains("--append needs an existing project"),
            "{argv:?}:\n{text}"
        );
        assert!(!s.file("missing.json").exists(), "no project was written");
    }
}

#[test]
fn a_corrupt_report_is_refused() {
    let s = Sandbox::new();
    s.write("bad.mp4.report.json", "{ not json");
    let out = s.run(&["report", "bad.mp4"]);
    assert!(!out.status.success(), "a corrupt report must fail");
    assert!(!merged(&out).contains("panicked"), "{}", merged(&out));
}

/// Argv is bytes on Unix, but a filename that is not UTF-8 is only half
/// portable: the string-flag half (clap) runs everywhere Unix, while a *real*
/// file at that name can only be created on Linux — macOS APFS rejects the
/// name with `EILSEQ`, so the raw-path property is tested on Linux alone.
/// Either way the bytes must never be rewritten lossily on the way in.
#[cfg(unix)]
#[test]
fn non_utf8_argv_is_refused_cleanly() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;

    let s = Sandbox::new();
    s.base();
    let bad = OsStr::from_bytes(b"bad-\xff.mp4");

    // A string flag: clap rejects the value as not UTF-8 (usage, exit 2)
    // instead of handing the shared grammar a replacement character. No file is
    // needed, so this holds on every Unix, macOS included.
    let out = s.run_os(&[OsStr::new("split"), OsStr::new("--at"), bad]);
    let text = merged(&out);
    assert!(
        !text.contains("panicked"),
        "a non-UTF-8 --at panicked:\n{text}"
    );
    assert_eq!(
        out.status.code(),
        Some(2),
        "a non-UTF-8 --at is a clap usage error:\n{text}"
    );
    assert!(
        text.contains("invalid UTF-8"),
        "clap's refusal should name UTF-8:\n{text}"
    );
    s.assert_loads("non-UTF-8 --at", &text);
}

#[cfg(unix)]
#[test]
fn non_utf8_export_and_trim_output_paths_refuse_before_rendering() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;

    let s = Sandbox::new();
    s.base();
    let bad = OsStr::from_bytes(b"out-\xff.mp4");
    for argv in [
        &[OsStr::new("export"), OsStr::new("-o"), bad][..],
        &[
            OsStr::new("trim"),
            OsStr::new("red.mp4"),
            OsStr::new("--in"),
            OsStr::new("0"),
            OsStr::new("--out"),
            OsStr::new("1"),
            OsStr::new("-o"),
            bad,
        ][..],
    ] {
        let out = s.run_os(argv);
        let text = merged(&out);
        assert!(!text.contains("panicked"), "{argv:?}: {text}");
        assert_eq!(out.status.code(), Some(1), "{argv:?}: {text}");
        assert!(text.contains("valid UTF-8"), "{argv:?}: {text}");
    }
    let lossy = s.file("out-\u{fffd}.mp4");
    assert!(
        !lossy.exists(),
        "a lossy output name must not be written: {}",
        lossy.display()
    );
}

#[test]
fn trim_refuses_an_overflowing_exact_rational_span() {
    let s = Sandbox::new();
    let out = s.run(&[
        "trim",
        "nope.mp4",
        "--in",
        "1/4611686018427387903",
        "--out",
        "2/4611686018427387901",
        "--output",
        "o.mp4",
    ]);
    let text = merged(&out);
    assert!(!text.contains("panicked"), "{text}");
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("too large to represent"), "{text}");
}

#[cfg(feature = "tui")]
#[test]
fn a_dump_refuses_an_oversized_or_invalid_grid() {
    let s = Sandbox::new();
    s.base();
    for (size, needle) in [
        ("65535x65535", "too large"),
        ("6000x3000", "too large"),
        ("abc", "invalid --dump-size"),
        ("0x30", "non-zero"),
    ] {
        let out = s.run(&["edit", "--dump", "--dump-size", size]);
        let text = merged(&out);
        assert_eq!(out.status.code(), Some(1), "{size}: {text}");
        assert!(!text.contains("panicked"), "{size}: {text}");
        assert!(text.contains(needle), "{size}: {text}");
    }
}

#[test]
fn a_truncated_cache_entry_is_rerendered() {
    let s = Sandbox::new();
    s.base();
    // Render a proxy (the effect clip) and the black filler (the timeline has
    // no gap — so add one first, or the black file is never made).
    s.ok(&["gap", "--at", "2", "--frames", "15"]);
    s.ok(&["effect", "eq", "--clip", "1", "--saturation", "0"]);
    s.ok(&["edl", "--track", "1"]);
    let cached = s.cached_mp4s();
    assert!(
        cached.len() >= 2,
        "expected a proxy and a black filler, cached {:?}",
        cached
    );
    // A stub left behind by a full disk must not be served forever: the hash
    // never changes, so nothing would re-render it.
    for file in &cached {
        fs::write(file, b"").expect("truncate a cache entry");
    }
    s.ok(&["edl", "--track", "1"]);
    for file in s.cached_mp4s() {
        let len = fs::metadata(&file).expect("a cache entry").len();
        assert!(len > 0, "{} is still empty", file.display());
    }
}

#[test]
fn output_plumbing() {
    let s = Sandbox::new();
    s.base();
    // A failed stdout write (a full disk) must exit cleanly. `/dev/full` is
    // Linux-only; the closed-pipe half below covers EPIPE on every platform.
    #[cfg(target_os = "linux")]
    {
        let sink = fs::File::create("/dev/full").expect("/dev/full");
        let status = s.run_with_stdout(&["media", "ls"], Stdio::from(sink));
        assert!(
            status.success(),
            "a failed stdout write crashed: {status:?}"
        );
    }
    // …and an early-closed pipe must not crash it either.
    let status = s.run_with_closed_pipe(&["media", "ls"]);
    assert!(
        status.code().is_some_and(|code| code <= 2),
        "a broken pipe crashed the CLI ({status:?})"
    );
}

#[test]
fn analysis_import_refuses_bad_input() {
    let s = Sandbox::new();
    s.base();
    s.write(
        "take.json",
        r#"{"words":[{"text":"take","start":"0/1","end":"1/1"}]}"#,
    );
    s.write("bad.json", "{");
    s.write(
        "late.json",
        r#"{"words":[{"text":"late","start":"0/1","end":"99/1"}]}"#,
    );
    let cases: &[(&str, &[&str])] = &[
        (
            "bad json",
            &["analysis", "import", "--asset", "1", "bad.json"],
        ),
        (
            "missing file",
            &["analysis", "import", "--asset", "1", "missing.json"],
        ),
        (
            "missing asset",
            &["analysis", "import", "--asset", "99", "take.json"],
        ),
        (
            "word past the asset",
            &["analysis", "import", "--asset", "1", "late.json"],
        ),
    ];
    for &(label, argv) in cases {
        let out = s.run(argv);
        let text = merged(&out);
        assert_eq!(out.status.code(), Some(1), "{label}: {text}");
        assert!(!text.contains("panicked"), "{label}: {text}");
    }
    s.assert_loads("analysis import garbage", "");
}

/// The hidden analyzer is a process boundary, so garbage on its stdin must be
/// answered or refused, never a panic. A malformed line gets a typed
/// `bad_request`; an over-cap line kills it before it can allocate the rest.
#[test]
fn the_analysis_analyzer_survives_malformed_and_oversized_lines() {
    use std::io::Write as _;
    use std::process::{Command, Stdio};

    fn spawn() -> std::process::Child {
        Command::new(env!("CARGO_BIN_EXE_nile"))
            .arg("analysis-analyzer")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn analysis-analyzer")
    }

    let mut child = spawn();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"{ not a json object\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let text = merged(&out);
    assert!(!text.contains("panicked"), "{text}");
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("bad_request"),
        "{text}"
    );

    let mut child = spawn();
    // One byte past the 1 MiB cap, no newline until the end.
    let huge = vec![b'a'; 1024 * 1024 + 1];
    let _ = child.stdin.as_mut().unwrap().write_all(&huge);
    let _ = child.stdin.as_mut().unwrap().write_all(b"\n");
    let out = child.wait_with_output().unwrap();
    let text = merged(&out);
    assert!(!text.contains("panicked"), "{text}");
    assert_eq!(
        out.status.code(),
        Some(1),
        "an over-cap line is fatal: {text}"
    );
}

// The diagnostic path runs without a monitor, but it still creates a scratch
// copy. A TMPDIR it cannot use must be refused cleanly (1), never panicked
// (101). Non-unix `temp_dir()` ignores TMPDIR, so this only means something
// on unix.
#[cfg(all(unix, feature = "tui"))]
#[test]
fn an_unwritable_tmpdir_cannot_panic_the_dump() {
    let s = Sandbox::new();
    s.base();
    let blocker = s.file("not-a-dir");
    fs::write(&blocker, b"x").expect("a regular file is not a directory");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(s.path())
        .args(["--project", P, "edit", "--dump"])
        .env("TMPDIR", blocker.join("child"))
        .output()
        .expect("spawn nile");
    let code = out.status.code().expect("an exit code");
    assert_eq!(code, 1, "a bad TMPDIR is a clean refusal: {}", merged(&out));
    assert!(
        !merged(&out).contains("panicked"),
        "a diagnostic must not panic: {}",
        merged(&out)
    );
}

#[cfg(feature = "tui")]
#[test]
fn a_dump_ignores_the_monitor_pane_flag_without_rex() {
    let s = Sandbox::new();
    s.base();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(s.path())
        .args(["--project", P, "edit", "--dump", "--monitor-pane"])
        .output()
        .expect("spawn nile");
    assert!(
        out.status.success(),
        "dump must not need Rex/mpv: {}",
        merged(&out)
    );
}

// `edit --dump` is the path users paste from; it must render an audio-only
// timeline (no video track) rather than assume the one-track base fixture.
#[cfg(all(unix, feature = "tui"))]
#[test]
fn a_dump_renders_an_audio_only_timeline() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["track", "add", "audio"]);
    s.ok(&["add", "red.mp4", "--track", "2", "--in", "0", "--out", "2"]);
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(s.path())
        .args(["--project", P, "edit", "--dump"])
        .output()
        .expect("spawn nile");
    let text = merged(&out);
    assert!(
        out.status.success(),
        "an audio-only dump must render: {text}"
    );
    assert!(text.contains("timeline"), "{text}");
    assert!(!text.contains("panicked"), "{text}");
}

#[test]
fn import_batch_with_zero_byte_media_pins_partial_import() {
    let s = Sandbox::new();
    s.ok(&["init"]);
    fs::write(s.file("empty.mp4"), b"").expect("empty file");
    let out = s.run(&["import", "red.mp4", "empty.mp4"]);
    let text = merged(&out);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(text.contains("empty.mp4"), "{text}");
    let project = nle_core::Project::load(&s.file(P)).expect("project loads");
    assert_eq!(project.media.len(), 1, "only the valid sibling imported");
    assert!(project.media[0].path.ends_with("red.mp4"));
}
