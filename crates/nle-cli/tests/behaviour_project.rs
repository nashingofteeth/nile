//! Behaviour: project state, history, cache, defaults and file layout.
//!

use nle_store::prelude::*;
mod common;

use std::fs;
use std::process::Command;

use common::behaviour::*;
use common::*;

#[test]
fn undo_redo_round_trip() {
    let s = Sandbox::new();
    s.base();
    let before = model_json(&s.file(P));
    s.ok(&["split", "--at", "1"]);
    s.ok(&["trim-out", "--at", "5"]);
    s.ok(&["gap", "--at", "3", "--frames", "15"]);
    s.ok(&["delete", "--clip", "3", "--ripple"]);
    s.ok(&["speed", "1", "200"]);
    let after = model_json(&s.file(P));
    let edited_revision = revision(&s.file(P));
    for _ in 0..5 {
        s.ok(&["undo"]);
    }
    assert_eq!(
        model_json(&s.file(P)),
        before,
        "5 undos restore the model (revision is monotonic)"
    );
    let undone_revision = revision(&s.file(P));
    assert!(
        undone_revision > edited_revision,
        "undo advances the revision ({edited_revision} → {undone_revision})"
    );

    for _ in 0..5 {
        s.ok(&["redo"]);
    }
    assert_eq!(
        model_json(&s.file(P)),
        after,
        "5 redos restore the model (revision is monotonic)"
    );
    let redone_revision = revision(&s.file(P));
    assert!(
        redone_revision > undone_revision,
        "redo advances the revision"
    );

    // A playhead-only save is not a model write.
    s.ok(&["seek", "2"]);
    assert_eq!(
        revision(&s.file(P)),
        redone_revision,
        "a playhead-only save leaves the revision alone"
    );
}

#[test]
fn a_forced_rebuild_keeps_the_revision_advancing() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["split", "--at", "1"]);
    let before = revision(&s.file(P));
    assert!(before > 0, "edits bump the revision");
    // `init --force` rebuilds the file from scratch. A rebuild must not
    // rewind the revision, or a stale compare-and-swap client would match
    // the replaced model and its write would be accepted.
    s.ok(&["init", "--force"]);
    let after = revision(&s.file(P));
    assert!(
        after > before,
        "the rebuild advanced from {before}, got {after}"
    );
}

#[test]
fn init_refuses_when_resetting_history_fails_and_leaves_project() {
    let s = Sandbox::new();
    s.base();
    let before = s.read(P);
    let sidecar = nle_store::state::history_path(&s.file(P));
    if sidecar.exists() {
        std::fs::remove_dir_all(&sidecar).unwrap();
    }
    std::fs::create_dir_all(&sidecar).unwrap();
    let out = s.run(&["init", "--force"]);
    assert!(!out.status.success(), "a blocked sidecar reset must refuse");
    assert_eq!(s.read(P), before, "the old project file is unchanged");
    assert!(sidecar.is_dir(), "the blocking sidecar path stays");
}

#[test]
fn undoable_track_rm_media_rm_imports() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["track", "add", "video"]);
    s.ok(&[
        "add", "blue.mp4", "--track", "2", "--at", "0", "--in", "0", "--out", "1",
    ]);
    s.ok(&["track", "rm", "2"]);
    s.ok(&["undo"]);
    s.export("b.mp4");
    s.assert_px("b.mp4", 0.5, BLUE, "the removed track's clip came back");

    // A pool with an unused asset: red+green placed, blue only pooled.
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4", "green.mp4", "blue.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "2"]);
    s.ok(&["add", "green.mp4", "--at", "2", "--in", "0", "--out", "2"]);
    s.ok(&["media", "rm", "3"]);
    let assets = s.ok(&["media", "ls"]);
    assert!(!assets.contains("#3"), "blue left the pool:\n{assets}");
    s.ok(&["undo"]);
    let assets = s.ok(&["media", "ls"]);
    assert!(assets.contains("#3"), "undo brought it back:\n{assets}");
    s.ok(&["import", "red.mp4"]);
    let assets = s.ok(&["media", "ls"]);
    assert!(
        assets.contains("3 asset(s)"),
        "re-importing dedupes:\n{assets}"
    );
}

#[test]
fn ripple_delete_keeps_a_separate_audio_track_in_sync() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4", "green.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "2"]);
    s.ok(&["add", "green.mp4", "--at", "2", "--in", "0", "--out", "2"]);
    s.ok(&["track", "add", "audio"]);
    s.ok(&[
        "add",
        "green.mp4",
        "--track",
        "2",
        "--in",
        "0",
        "--out",
        "2",
    ]);
    s.ok(&[
        "add", "red.mp4", "--track", "2", "--at", "2", "--in", "0", "--out", "2",
    ]);
    // Removing the base head must remove the same span from the audio track.
    s.ok(&["delete", "--clip", "1", "--ripple"]);

    let p = nle_core::Project::load(&s.file(P)).unwrap();
    let base = p.timeline.track(0).unwrap();
    assert_eq!(base.segments.len(), 1, "the base kept only green");
    assert_eq!(base.end(), nle_core::time::Seconds::from_integer(2));
    let audio = p.timeline.track(1).unwrap();
    assert_eq!(audio.segments.len(), 1, "{:?}", audio.segments);
    assert_eq!(audio.start_of(0), nle_core::time::Seconds::from_integer(0));
    assert_eq!(audio.end(), nle_core::time::Seconds::from_integer(2));
    let nle_core::timeline::Segment::Clip(c) = &audio.segments[0] else {
        panic!("expected the surviving audio clip")
    };
    assert!(
        p.asset(c.asset)
            .unwrap()
            .path
            .to_string_lossy()
            .ends_with("red.mp4"),
        "the red audio at 2 s slid to 0 s"
    );
}

/// A 0.005 s tone is below one frame at 30 fps (0.15 frames). With no `--out`
/// the probed asset duration drives the clip, so the clamp after the edit must
/// drop it and say why, leaving no zero-width sliver for the export to skip —
/// and the project must load again, because "dropped" is a model write, not a
/// refusal.
#[test]
fn a_sub_frame_audio_clip_is_dropped_with_a_note() {
    let s = Sandbox::new();
    s.local_base(); // 30 fps: red 0–2, green 2–4, blue 4–6
    assert!(
        s.duration("subframe.m4a") < 1.0 / 30.0,
        "subframe.m4a is not below one frame at 30 fps"
    );
    s.ok(&["track", "add", "audio"]);
    let out = s.run(&[
        "add",
        "subframe.m4a",
        "--track",
        "2",
        "--at",
        "0",
        "--in",
        "0",
    ]);
    let text = merged(&out);
    assert!(out.status.success(), "{text}");
    assert!(!text.contains("panicked"), "{text}");
    assert!(
        text.contains("holds no whole frame"),
        "the clamp must name the drop:\n{text}"
    );
    s.assert_loads("sub-frame audio clip", &text);

    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let audio = &project["sequences"][0]["timeline"]["tracks"][1];
    assert_eq!(
        audio["kind"], "Audio",
        "the track survives its dropped clip"
    );
    assert!(
        audio["segments"]
            .as_array()
            .is_some_and(|segments| segments.iter().all(|seg| seg.get("Clip").is_none())),
        "the sub-frame clip is not on the track:\n{audio:#}"
    );
}

/// The other half of the sub-frame clamp: a video source shorter than one
/// frame at the sequence rate is dropped with the same note, leaving no clip
/// for the export — so the programme length is unchanged.
#[test]
fn a_sub_frame_video_clip_is_dropped_with_a_note() {
    let s = Sandbox::new();
    s.local_base(); // 30 fps: red 0–2, green 2–4, blue 4–6
    assert!(
        s.duration("subvid.mp4") < 1.0 / 30.0,
        "subvid.mp4 is not below one frame at 30 fps"
    );
    let out = s.run(&["add", "subvid.mp4", "--at", "6", "--in", "0"]);
    let text = merged(&out);
    assert!(out.status.success(), "{text}");
    assert!(!text.contains("panicked"), "{text}");
    assert!(
        text.contains("holds no whole frame"),
        "the clamp must name the drop:\n{text}"
    );
    s.assert_loads("sub-frame video clip", &text);

    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let video = &project["sequences"][0]["timeline"]["tracks"][0];
    assert_eq!(
        video["segments"].as_array().map(Vec::len),
        Some(3),
        "the sub-frame clip is not on the track:\n{video:#}"
    );

    s.export("v.mp4");
    s.assert_dur(
        "v.mp4",
        6.0,
        "the dropped sub-frame clip leaves the export length unchanged",
    );
}

#[test]
fn importing_a_directory_is_one_undoable_batch() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    let batch = s.path().join("batch");
    fs::create_dir(&batch).unwrap();
    fs::copy(s.file("red.mp4"), batch.join("red.mp4")).unwrap();
    fs::copy(s.file("green.mp4"), batch.join("green.mp4")).unwrap();
    fs::copy(s.file("notmedia.txt"), batch.join("ignore.txt")).unwrap();

    s.ok(&["import", "batch"]);
    let assets = s.ok(&["media", "ls"]);
    assert!(assets.contains("2 asset(s)"), "{assets}");
    assert!(!assets.contains("ignore.txt"), "{assets}");

    s.ok(&["undo"]);
    let assets = s.ok(&["media", "ls"]);
    assert!(
        assets.contains("media pool is empty") || assets.contains("0 asset(s)"),
        "one undo removes the batch:\n{assets}"
    );
}

#[test]
fn cli_only_guards() {
    let s = Sandbox::new();
    let out = s.err(&["trim", "red.mp4", "--in", "0", "--out", "99", "-o", "t.mp4"]);
    assert!(
        out.contains("beyond the file's duration"),
        "trim refuses an --out past the end:\n{out}"
    );

    s.base();
    let out = s.err(&["effect", "crop", "--clip", "1", "--x", "101"]);
    assert!(
        out.contains("0–100"),
        "an out-of-range crop inset is refused:\n{out}"
    );
    let out = s.err(&["effect", "lut", "--clip", "1", "--path", ""]);
    assert!(
        out.contains("needs --path"),
        "an empty LUT path is refused:\n{out}"
    );
    let out = s.err(&["export", "-o", "."]);
    assert!(
        out.contains("Error opening output"),
        "a failed export names the reason:\n{out}"
    );
    let first = s.ok(&["media", "ls"]);
    assert!(
        first.lines().next().unwrap_or("").contains("asset(s)"),
        "piped output survives an early-closed consumer:\n{first}"
    );

    // Effects are video filters: on an audio track they would be stored but
    // never reach the graph, so the action refuses instead. `--clip` finds the
    // clip's own track (as delete/yank/speed do), so the guard is reached by
    // putting the clip on the audio track.
    s.ok(&["track", "add", "audio"]);
    s.ok(&["add", "red.mp4", "--track", "2", "--in", "0", "--out", "1"]);
    let out = s.err(&["effect", "eq", "--clip", "4"]);
    assert!(
        out.contains("video clips"),
        "an effect on an audio track is refused:\n{out}"
    );
}

// `nile cache prune` is the only thing that deletes proxy renders: age-based
// on the file's mtime, and never implicit.
#[test]
fn cache_prune_is_explicit_and_age_based() {
    use std::time::{Duration, SystemTime};

    let s = Sandbox::new();
    s.base();
    let dir = s.cache_dir().join("proxy");
    fs::create_dir_all(&dir).unwrap();
    let now = SystemTime::now();
    let write = |name: &str, len: usize, age: Duration| {
        let path = dir.join(name);
        fs::write(&path, vec![0u8; len]).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(now - age))
            .unwrap();
    };
    write("aaaa.mp4", 100, Duration::from_secs(31 * 24 * 3600));
    write("bbbb.mp4", 200, Duration::from_secs(3600));
    // The visual cache is a directory tree, not a flat file.
    let visual = s.cache_dir().join("visual").join("seq-1-clip-1");
    fs::create_dir_all(&visual).unwrap();
    fs::write(visual.join("manifest.json"), b"{}").unwrap();
    fs::File::open(&visual)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(now - Duration::from_secs(31 * 24 * 3600)))
        .unwrap();
    let perception = s.cache_dir().join("perception");
    fs::create_dir_all(&perception).unwrap();
    let stale_sheet = perception.join("0000000000000000.ppm");
    fs::write(&stale_sheet, b"P6\n1 1\n255\n\0\0\0").unwrap();
    fs::File::options()
        .write(true)
        .open(&stale_sheet)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(now - Duration::from_secs(31 * 24 * 3600)))
        .unwrap();

    // An ordinary command sweeps nothing: pruning is explicit.
    s.ok(&["show"]);
    assert!(dir.join("aaaa.mp4").exists(), "no implicit sweep");
    assert!(visual.exists(), "no implicit visual sweep");

    let out = s.ok(&["cache", "prune", "--dry-run"]);
    assert!(out.contains("would remove 1"), "{out}");
    assert!(
        out.contains("visual:"),
        "the visual cache is reported:\n{out}"
    );
    assert!(dir.join("aaaa.mp4").exists(), "a dry run deletes nothing");
    assert!(visual.exists(), "a dry run keeps the visual entry");

    let out = s.ok(&["cache", "prune"]);
    assert!(out.contains("removed 1"), "{out}");
    assert!(
        out.contains("visual:"),
        "the visual cache is reported:\n{out}"
    );
    assert!(
        out.contains("analysis:"),
        "the analysis sample sweep is reported too:\n{out}"
    );
    assert!(
        out.contains("perception:"),
        "the perception sheet sweep is reported too:\n{out}"
    );
    assert!(!dir.join("aaaa.mp4").exists(), "the old entry is gone");
    assert!(!visual.exists(), "the old visual entry is gone");
    assert!(!stale_sheet.exists(), "the old perception sheet is gone");
    assert!(dir.join("bbbb.mp4").exists(), "the young entry is kept");

    let out = s.err(&["cache", "prune", "--days", "0"]);
    assert!(out.contains("at least 1"), "0 days is refused:\n{out}");
}

#[test]
fn the_default_project_is_nile_json() {
    let dir = tempfile::tempdir().unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_nile"))
        .arg("init")
        .current_dir(dir.path())
        .output()
        .expect("run init");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(dir.path().join("nile.json").exists());
    assert!(!dir.path().join("nle.json").exists());
}

#[test]
fn the_default_project_can_be_configured_per_directory() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_nile"))
            .args(args)
            .current_dir(dir.path())
            .output()
            .expect("run nile")
    };

    let out = run(&["default", "trip.json"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(dir.path().join(".nile/config.json").exists());

    let out = run(&["init"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(dir.path().join("trip.json").exists());

    let out = run(&["show"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("trip.json"));

    // --project still wins over the directory default.
    let out = run(&["-p", "other.json", "init"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = run(&["show", "-p", "other.json"]);
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("other.json"));

    let out = run(&["default", "--unset"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!dir.path().join(".nile/config.json").exists());
    let out = run(&["default"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains("nile.json (fallback)"));
}

#[test]
fn edit_refuses_a_missing_terminal() {
    // `Command::output()` gives nile pipes, not a TTY. ratatui would panic
    // while taking the terminal, breaking the CLI's 0/1/2 exit contract.
    let s = Sandbox::new();
    s.base();
    let out = s.run(&["edit"]);
    let text = merged(&out);
    assert!(!text.contains("panicked"), "{text}");
    assert!(
        out.status.code().is_some_and(|code| code <= 2),
        "edit exited {:?}: {text}",
        out.status.code()
    );
    #[cfg(feature = "tui")]
    assert!(text.contains("needs a terminal"), "{text}");
}

#[cfg(target_os = "macos")]
#[test]
fn the_preview_preset_encodes_with_videotoolbox() {
    // Linux has no VideoToolbox, so the macOS job is the only place this
    // argv runs end to end: the platform engine, the yuv420p tail and the
    // pixels. `hardware_encoder()` picking VAAPI here would fall back to CPU.
    let s = Sandbox::new();
    s.base();
    let out = s.ok(&["export", "-o", "pv.mp4", "--preset", "preview"]);
    assert!(
        !out.contains("CPU fallback"),
        "preview fell back to CPU: {out}"
    );
    assert_eq!(s.video_tag("pv.mp4"), "avc1", "not H.264: {out}");
    s.assert_dur("pv.mp4", 6.0, "the preview keeps the sequence length");
    s.assert_px("pv.mp4", 1.0, RED, "red under VideoToolbox");
    s.assert_px("pv.mp4", 3.0, GREEN, "green under VideoToolbox");
    s.assert_px("pv.mp4", 5.0, BLUE, "blue under VideoToolbox");
}

#[cfg(target_os = "macos")]
#[test]
fn a_missing_hardware_encoder_retries_on_cpu() {
    // macOS has no /dev/dri, so VAAPI cannot initialize: the whole graph must
    // be retried on libx264 and say so, not fail. No Linux CI can assert this
    // because VAAPI may actually be there.
    let s = Sandbox::new();
    s.base();
    let out = s.ok(&["export", "-o", "fallback.mp4", "--encoder", "vaapi"]);
    assert!(out.contains("CPU fallback"), "no fallback notice: {out}");
    s.assert_dur("fallback.mp4", 6.0, "the retry renders the same film");
    s.assert_px("fallback.mp4", 3.0, GREEN, "the retry's pixels");
}

// The stored playhead is what the next command and the TUI open on, so a
// length-changing CLI edit must leave it inside the timeline — `run_cli_action`
// used to persist no cursor at all, leaving it past the new end.
#[test]
fn a_cli_edit_keeps_the_stored_playhead_inside_the_timeline() {
    let s = Sandbox::new();
    s.base(); // red 0–2, green 2–4, blue 4–6
    s.ok(&["seek", "5"]);
    let out = s.ok(&["delete", "--at", "5", "--ripple"]);
    assert!(!out.contains("playhead f"), "a delete has no frame: {out}");
    let loaded = nle_core::Project::load(&s.file(P)).expect("the edit persisted");
    assert!(
        loaded.playhead <= loaded.last_frame(),
        "stored {} but the last frame is {}",
        nle_core::format_seconds(&loaded.playhead),
        nle_core::format_seconds(&loaded.last_frame())
    );

    // An edit that does carry a frame announces the one it stored, not the
    // frame it asked for (undo restores the position the delete was made from).
    let out = s.ok(&["undo"]);
    let loaded = nle_core::Project::load(&s.file(P)).expect("the undo persisted");
    let announced = out
        .rsplit("(playhead f")
        .next()
        .and_then(|tail| tail.split(')').next())
        .and_then(|frame| frame.parse::<i64>().ok())
        .unwrap_or_else(|| panic!("no playhead frame in: {out}"));
    let announced_at = nle_core::frame_to_secs(loaded.fps.as_ref(), announced);
    assert!(
        (announced_at - nle_core::secs_f64(&loaded.playhead)).abs() < 1e-9,
        "announced f{announced} ({announced_at} s) but stored {} s",
        nle_core::secs_f64(&loaded.playhead)
    );
}

// A clip-addressed action has no time of its own. The undo anchor is the
// stored cursor, not frame 0: `nile seek 4; effect ... --clip 1; undo` must
// return to 4, or every one-shot edit parks the next session at the start.
#[test]
fn a_cli_effect_undo_restores_the_stored_playhead() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["seek", "4"]);
    s.ok(&["effect", "eq", "--clip", "1", "--brightness", "0.1"]);
    let out = s.ok(&["undo"]);
    let loaded = nle_core::Project::load(&s.file(P)).expect("the undo persisted");
    assert_eq!(
        loaded.playhead,
        nle_core::Seconds::from_integer(4),
        "undo returned to frame 0 instead of the stored cursor:\n{out}"
    );
}

// A LUT path crosses two parsers: `:` splits filter options, `,` separates
// option values and `'` closes the graph quote, so each needs its own escape;
// a backslash is the escape character itself, so it needs doubling. The unit
// test pins the emitted string; only a real ffmpeg run proves the string
// parses, and a comma needs a different escape from the others.
#[test]
fn a_lut_path_with_metacharacters_exports() {
    const CUBE: &str = "LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n";
    for name in [
        "a:b'c[;x].cube",
        "a,b:c'[;x].cube",
        "a\\b:c'[;x].cube",
        "a,b'c\\[;x].cube",
    ] {
        let s = Sandbox::new();
        s.base();
        let lut = s.file(name);
        std::fs::write(&lut, CUBE).expect("write the LUT");
        s.ok(&[
            "effect",
            "lut",
            "--clip",
            "1",
            "--path",
            lut.to_str().expect("utf-8 path"),
        ]);
        s.ok(&["export", "-o", "lut.mp4"]);
        s.assert_dur(
            "lut.mp4",
            6.0,
            &format!("the export parses the escaped path {name:?}"),
        );
    }
}

// A directory symlink is a second spelling of the directory, not a canonical
// path: an edit addressed through `alias/nile.json` must still keep its state
// in the real tree. This says nothing about a symlinked *file* — whether that
// is canonicalized stays a separate finding.
#[cfg(unix)]
#[test]
fn a_symlinked_project_directory_keeps_state_beside_the_real_file() {
    let s = Sandbox::new();
    s.base(); // red 0–2, green 2–4, blue 4–6
    let real = s.path().join("real");
    fs::create_dir_all(&real).expect("real/");
    fs::copy(s.file(P), real.join("nile.json")).expect("copy the project");
    std::os::unix::fs::symlink("real", s.path().join("alias")).expect("alias -> real");

    // An edit addressed through the link …
    s.ok_on("alias/nile.json", &["split", "--at", "1"]);

    // … persisted in the file the link points at …
    let text = fs::read_to_string(real.join("nile.json")).expect("the real project file");
    let project: serde_json::Value = serde_json::from_str(&text).expect("the project JSON");
    let segments = &project["sequences"][0]["timeline"]["tracks"][0]["segments"];
    assert!(
        segments.as_array().is_some_and(|segs| segs.len() >= 4),
        "the split through the symlink did not land: {text}"
    );

    // `alias` is a symlink to `real`, so `alias/.nile` and `real/.nile` are
    // the same directory: what matters is that the history lands in the real
    // tree, and that no second `.nile` appears beside the sandbox's other
    // entries.
    let history = nle_store::state::history_path(&real.join("nile.json"));
    assert!(
        history.is_file(),
        "history is not under the real project's state dir: {history:?} in {:?}",
        fs::read_dir(&real)
            .map(|entries| entries.flatten().map(|e| e.path()).collect::<Vec<_>>())
            .unwrap_or_default()
    );
    assert!(
        !s.path().join(".nile").exists(),
        "state leaked into the sandbox root beside the alias"
    );
}

// A symlinked project *file* is the same project under another name: an edit
// made through `alias.json` must be visible when the real spelling undoes it.
// `state_dir` canonicalizes the project path, so both spellings key the same
// `.nile/project-p.json/` history instead of an `.nile/project-alias.json/`.
#[cfg(unix)]
#[test]
fn a_symlinked_project_file_shares_one_history() {
    let s = Sandbox::new();
    s.base(); // red 0–2, green 2–4, blue 4–6
    std::os::unix::fs::symlink("p.json", s.path().join("alias.json"))
        .expect("alias.json -> p.json");

    let segments = |s: &Sandbox| -> usize {
        let project: serde_json::Value =
            serde_json::from_str(&s.read(P)).expect("the project JSON");
        project["sequences"][0]["timeline"]["tracks"][0]["segments"]
            .as_array()
            .expect("segments")
            .len()
    };
    assert_eq!(segments(&s), 3, "the base fixture's three clips");

    // An edit through the alias …
    s.ok_on("alias.json", &["split", "--at", "1"]);
    assert_eq!(segments(&s), 4, "the split through the alias persisted");

    // … is undone through the real spelling, so the two share one history.
    s.ok(&["undo"]);
    assert_eq!(segments(&s), 3, "the real spelling undid the alias's split");

    // State lives under the real file's key, never the alias's. Check
    // existence physically: /var vs /private/var makes macOS paths differ
    // lexically while naming the same directory.
    let state = s.state_dir();
    assert!(
        state.join("history.json").is_file(),
        "history is not under the real project's state dir: {state:?}"
    );
    assert_eq!(
        state.file_name(),
        Some(std::ffi::OsStr::new("project-p.json")),
        "the key names the real file: {state:?}"
    );
    let entries: Vec<_> = fs::read_dir(s.path().join(".nile"))
        .map(|entries| entries.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    assert_eq!(entries.len(), 1, "only one state dir: {entries:?}");
    assert!(
        !s.path().join(".nile").join("alias").exists(),
        "the alias grew its own state directory: {entries:?}"
    );
}

// A refused `add` must not leave its probe in the pool: the source range is
// validated before the recorded import, so the pool and the file stay put.
#[test]
fn a_refused_add_leaves_no_phantom_asset() {
    let s = Sandbox::new();
    s.base();
    fs::copy(s.file("red.mp4"), s.file("extra.mp4")).expect("copy media");
    let before = s.read(P);

    let err = s.err(&["add", "extra.mp4", "--in", "5", "--out", "2"]);
    assert!(err.contains("--in must be before --out"), "{err}");

    let assets = s.ok(&["media", "ls"]);
    assert!(
        !assets.contains("extra.mp4"),
        "the refused add pooled a phantom asset:\n{assets}"
    );
    assert_eq!(s.read(P), before, "a refused add wrote the project");

    // The same must hold when the import succeeds but the paste the catalog
    // refuses does not: at a blend boundary the asset must not persist.
    s.ok(&["transition", "--at", "2", "--dur", "1"]);
    let before = s.read(P);
    let err = s.err(&["add", "extra.mp4", "--at", "1", "--in", "0", "--out", "1"]);
    assert!(err.contains("transition"), "{err}");
    let assets = s.ok(&["media", "ls"]);
    assert!(
        !assets.contains("extra.mp4"),
        "a refused paste persisted the import:\n{assets}"
    );
    assert_eq!(s.read(P), before, "a refused paste wrote the project");
}

// A one-shot CLI write creates the state directory without a session lock;
// history/clipboard/analysis must still be owner-only.
#[cfg(unix)]
#[test]
fn a_one_shot_write_keeps_the_state_directory_private() {
    use std::os::unix::fs::PermissionsExt;
    let s = Sandbox::new();
    s.local_base();
    let mode = std::fs::metadata(s.state_dir())
        .expect("state dir")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o700, "history and clipboard are owner-only");
}

// `--version` names the product and every schema a binary can match against a
// project file, so a stale install is diagnosable without opening anything.
#[test]
fn version_names_the_product_and_schema() {
    let out = Command::new(env!("CARGO_BIN_EXE_nile"))
        .arg("--version")
        .output()
        .expect("run nile --version");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    for want in [
        format!("nile {}", env!("CARGO_PKG_VERSION")),
        format!("project v{}", nle_core::project::PROJECT_VERSION),
        format!("history v{}", nle_core::edit::HISTORY_VERSION),
        format!("protocol v{}", nle_protocol::PROTOCOL_VERSION),
        // RENDER_VERSION/EVIDENCE_VERSION are crate-private; pin the values
        // here so a binary-level divergence cannot hide behind the unit test.
        "render 16".to_string(),
        "evidence 2".to_string(),
    ] {
        assert!(text.contains(&want), "missing {want:?} in:\n{text}");
    }
}

// A fresh directory needs no `nile init` to open the TUI: `edit --dump`
// renders the empty project it would start with, and writes nothing.
#[cfg(feature = "tui")]
#[test]
fn edit_dump_opens_a_fresh_directory_without_init() {
    let s = Sandbox::new();
    let out = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(s.path())
        .args(["edit", "--dump"])
        .output()
        .expect("spawn nile");
    let text = merged(&out);
    assert!(out.status.success(), "fresh dir dump must render: {text}");
    assert!(!text.contains("panicked"), "{text}");
    assert!(text.contains("project: nile.json"), "{text}");
    assert!(text.contains("0 clip(s)"), "{text}");
    assert!(
        !s.file(P).exists(),
        "the diagnostic must not create nile.json"
    );
}
