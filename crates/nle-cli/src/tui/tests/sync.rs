use super::super::actions::{edit_delete, run_action};
use super::super::keys::visual::visual_key;
use super::super::keys::{handle_key, set_active_track};
use super::super::motion::{fmt_timecode, secs};
use super::*;
use nle_core::time::Seconds;
use nle_core::{Action, Armed, Project, Target};

// The transport flush: a move is detected in frames (the two float
// paths can differ in the last ulp, which must not retrigger it), and
// flushing writes the cursor `nile seek` reads.
#[test]
fn adopting_a_remote_change_takes_the_server_cursor() {
    let path = temp_project_path("remote-adopt-cursor");
    asset_project().save(&path).unwrap();
    let mut app = App::new(asset_project(), path.clone());
    app.playhead = 100.0;
    app.project.set_playhead(1.0);
    adopt_remote_change(&mut app);
    assert_eq!(app.playhead, 1.0, "the server owns the adopted cursor");
    assert!(!playhead_moved(&app));
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

#[test]
fn transport_moves_flush_the_stored_playhead() {
    let path = temp_project_path("transport-flush");
    asset_project().save(&path).unwrap();
    let mut app = App::new(asset_project(), path.clone());
    app.loaded = true;
    assert!(
        !playhead_moved(&app),
        "the session starts on the stored frame"
    );

    // A transport key moves the playhead; the diff notices it.
    handle_key(&mut app, &FakeMpv::new(), key('l'));
    assert_eq!(app.playhead, 1.0);
    assert!(playhead_moved(&app));
    persist_playhead(&mut app).unwrap();
    assert_eq!(
        Project::load(&path).unwrap().playhead,
        Seconds::from_integer(1)
    );
    assert!(!playhead_moved(&app), "flushing clears the diff");

    // Sub-frame noise must not look like a move.
    app.playhead = secs(&app.project.playhead) + 1e-9;
    assert!(!playhead_moved(&app), "frame-granular, not float-granular");
    assert!(
        !app.external_change(),
        "our own save is not a foreign change"
    );
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

// A shell write (`nile seek`, `nile yank`, an edit) is adopted within a
// tick instead of being clobbered by our next save.
#[test]
fn a_foreign_write_is_seen_and_adopted() {
    let path = temp_project_path("watch-adopt");
    watchable_project().save(&path).unwrap();
    let mut app = App::new(watchable_project(), path.clone());
    assert!(!app.external_change(), "we start in sync with the file");

    // The shell parks the cursor and yanks a gap into the register.
    let mut p = Project::load(&path).unwrap();
    p.set_playhead(3.0);
    p.save(&path).unwrap();
    let reg = nle_core::Register::of(
        &p,
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(2),
        }),
    );
    nle_store::save_register(&path, Some(&reg)).unwrap();

    assert!(app.external_change());
    assert!(watch_foreign(&mut app), "Normal mode adopts it right away");
    reload_project(&mut app, &FakeMpv::new(), true).unwrap();
    assert_eq!(app.playhead, 3.0, "the shell's cursor");
    assert_eq!(app.project.register(), Some(&reg), "and its yank");
    assert!(!app.external_change(), "the watch re-baselines");
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

// A shell editing the legacy adjacent history sidecar is a foreign write too;
// it is seen, named and adopted rather than hidden behind a stale save.
#[test]
fn a_foreign_legacy_history_write_is_seen_and_adopted() {
    let path = temp_project_path("legacy-history-watch");
    watchable_project().save(&path).unwrap();
    let mut doc = nle_core::Document::new(Project::load(&path).unwrap());
    doc.edit(&Action::Split { track: 0, at: 1.0 }, 0.0, &mut None)
        .unwrap();
    doc.save_history(&path).unwrap();
    let current = nle_core::Histories::sidecar_path(&path);
    let legacy = nle_store::state::legacy_history_path(&path);
    std::fs::copy(&current, &legacy).unwrap();
    std::fs::remove_file(&current).unwrap();

    let mut app = App::with_session(Session::load(&path).unwrap());
    assert_eq!(app.project.depth(), 1, "loaded the legacy stack");
    assert!(
        !app.external_change(),
        "we start in sync with the legacy sidecar"
    );

    let foreign = nle_core::Document::new(Project::load(&path).unwrap());
    foreign.save_history(&path).unwrap();
    std::fs::copy(&current, &legacy).unwrap();
    std::fs::remove_file(&current).unwrap();

    let name = legacy.file_name().unwrap().to_str().unwrap().to_string();
    assert!(app.external_change(), "the foreign legacy write is seen");
    assert_eq!(app.foreign_file(), Some(name));
    assert!(watch_foreign(&mut app), "Normal mode adopts it right away");
    reload_project(&mut app, &FakeMpv::new(), true).unwrap();
    assert_eq!(app.project.depth(), 0, "the adopted legacy stack is loaded");
    assert!(!app.external_change(), "the watch re-baselines");
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&legacy);
    let _ = std::fs::remove_file(&current);
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

#[test]
fn a_foreign_legacy_register_write_is_seen() {
    let path = temp_project_path("legacy-register-watch");
    let p = watchable_project();
    p.save(&path).unwrap();
    let reg = nle_core::Register::of(
        &p,
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(2),
        }),
    );
    nle_store::save_register(&path, Some(&reg)).unwrap();
    let current = nle_store::register_path(&path);
    let legacy = nle_store::state::legacy_clipboard_path(&path);
    std::fs::copy(&current, &legacy).unwrap();
    std::fs::remove_file(&current).unwrap();
    let app = App::new(watchable_project(), path.clone());
    assert_eq!(app.project.register(), Some(&reg));
    assert!(!app.external_change(), "we start in sync");

    std::fs::write(&legacy, b"{}\n").unwrap();
    let name = legacy.file_name().unwrap().to_str().unwrap().to_string();
    assert!(app.external_change(), "the legacy clipboard write is seen");
    assert_eq!(app.foreign_file(), Some(name));
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&legacy);
    let _ = std::fs::remove_file(&current);
}

// `R` is a manual reload: it must keep the live cursor, while a foreign
// write still adopts the shell's saved playhead.
#[test]
fn a_user_reload_keeps_the_live_playhead() {
    let path = temp_project_path("reload-keep");
    watchable_project().save(&path).unwrap();
    let mut app = App::new(watchable_project(), path.clone());
    app.playhead = 2.0;

    reload_project(&mut app, &FakeMpv::new(), false).unwrap();
    assert_eq!(app.playhead, 2.0, "the manual reload stays put");

    // A shell moved the stored playhead; adopting it (foreign reload)
    // still follows the file.
    let mut p = Project::load(&path).unwrap();
    p.set_playhead(1.0);
    p.save(&path).unwrap();
    reload_project(&mut app, &FakeMpv::new(), true).unwrap();
    assert_eq!(app.playhead, 1.0, "a foreign reload adopts the cursor");

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

// A manual reload clamps the live cursor into a shorter timeline.
#[test]
fn a_user_reload_clamps_a_stale_playhead() {
    let path = temp_project_path("reload-clamp");
    watchable_project().save(&path).unwrap();
    let mut app = App::new(watchable_project(), path.clone());
    app.playhead = 100.0; // past the 7 s fixture
    reload_project(&mut app, &FakeMpv::new(), false).unwrap();
    assert!(app.playhead <= app.last_frame());
    assert!(app.playhead >= 0.0);

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

// The guard: never write over a change we haven't seen.
#[test]
fn a_foreign_write_is_not_clobbered() {
    let path = temp_project_path("watch-guard");
    watchable_project().save(&path).unwrap();
    let mut app = App::new(watchable_project(), path.clone());
    let mut p = Project::load(&path).unwrap();
    p.set_playhead(3.0);
    p.save(&path).unwrap();

    app.playhead = 5.0;
    assert!(!persist_playhead(&mut app).unwrap(), "the guard refuses");
    assert_eq!(
        Project::load(&path).unwrap().playhead,
        Seconds::from_integer(3),
        "the shell's cursor survived"
    );
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

// The register is shared too (`nile yank`/`nile paste`): an action that
// saves it must check for a shell's yank first, or the write re-stamps the
// file and `persist_and_refresh` can no longer see the change it covered.
#[test]
fn a_foreign_register_write_is_not_clobbered() {
    let path = temp_project_path("register-guard");
    watchable_project().save(&path).unwrap();
    let p = Project::load(&path).unwrap();
    // The session opens while the file holds our yank (R1)...
    let r1 = nle_core::Register::of(
        &p,
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(2),
        }),
    );
    nle_store::save_register(&path, Some(&r1)).unwrap();
    let mut app = App::new(watchable_project(), path.clone());
    assert_eq!(app.project.register(), Some(&r1));

    // ...then a shell yanks a different gap into the same sidecar (R2).
    let r2 = nle_core::Register::of(
        &p,
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(4),
        }),
    );
    nle_store::save_register(&path, Some(&r2)).unwrap();
    let foreign = std::fs::read(nle_store::register_path(&path)).unwrap();
    assert!(app.external_change(), "the shell's yank is seen");

    // `run_action` saves the register, so it hits the guard and adopts the
    // shell's yank instead of writing ours over it.
    let applied = run_action(
        &mut app,
        &FakeMpv::new(),
        &Action::Yank {
            track: 0,
            target: Target::At(1.0),
        },
    );
    assert!(!applied, "the refused action is not reported as applied");
    assert_eq!(
        std::fs::read(nle_store::register_path(&path)).unwrap(),
        foreign,
        "the shell's yank survived"
    );
    assert_eq!(
        app.project.register(),
        Some(&r2),
        "the session adopted the shell's yank"
    );
    assert!(
        app.message
            .contains("not saved: clipboard.json changed on disk (reloaded)"),
        "{}",
        app.message
    );
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

// A register-only foreign write must not block an unrelated project edit:
// only the register write is refused. In a held mode the adoption stays with
// `watch_foreign`, so the mode's indices are not invalidated mid-edit.
#[test]
fn a_visual_delete_ignores_a_foreign_register() {
    let path = temp_project_path("visual-register");
    watchable_project().save(&path).unwrap();
    let p = Project::load(&path).unwrap();
    let ours = nle_core::Register::of(
        &p,
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(2),
        }),
    );
    nle_store::save_register(&path, Some(&ours)).unwrap();
    let mut app = App::new(watchable_project(), path.clone());
    app.mode = Mode::Visual(VisualState {
        track: 0,
        anchor: 0,
        cursor: 0,
    });
    let project_before = std::fs::read(&path).unwrap();

    // The shell yanks into the shared register while visual mode is open.
    let foreign = nle_core::Register::of(
        &p,
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(1),
        }),
    );
    nle_store::save_register(&path, Some(&foreign)).unwrap();
    let register_before = std::fs::read(nle_store::register_path(&path)).unwrap();

    visual_key(&mut app, &FakeMpv::new(), key('d'));

    assert!(
        matches!(app.mode, Mode::Normal),
        "the range delete applied (and left visual mode)"
    );
    assert!(
        !app.message.contains("not saved"),
        "the edit notice survived: {}",
        app.message
    );
    assert_ne!(
        std::fs::read(&path).unwrap(),
        project_before,
        "the delete saved the project"
    );
    assert_eq!(
        std::fs::read(nle_store::register_path(&path)).unwrap(),
        register_before,
        "the shell's register survived"
    );
    assert!(
        app.external_change(),
        "the register stays foreign until watch_foreign adopts it"
    );
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

#[test]
fn a_foreign_register_does_not_block_the_playhead_save() {
    let path = temp_project_path("register-playhead");
    watchable_project().save(&path).unwrap();
    let p = Project::load(&path).unwrap();
    let foreign = nle_core::Register::of(
        &p,
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(1),
        }),
    );
    let mut app = App::new(watchable_project(), path.clone());
    nle_store::save_register(&path, Some(&foreign)).unwrap();
    assert!(app.external_change());

    app.playhead = 2.0;
    assert!(
        persist_playhead(&mut app).unwrap(),
        "a register-only change does not block the project write"
    );
    assert_eq!(
        Project::load(&path).unwrap().playhead,
        Seconds::from_integer(2)
    );
    assert!(app.external_change(), "the register is still foreign");
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

// `dd` yanks first; a refused yank must stop the composite so the delete
// cannot save with the shell's register and replace the adoption notice.
#[test]
fn dd_after_a_foreign_register_keeps_notice_or_refuses() {
    let path = temp_project_path("dd-register");
    watchable_project().save(&path).unwrap();
    let p = Project::load(&path).unwrap();
    let ours = nle_core::Register::of(
        &p,
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(2),
        }),
    );
    nle_store::save_register(&path, Some(&ours)).unwrap();
    let mut app = App::new(watchable_project(), path.clone());
    app.playhead = 1.0;

    let foreign = nle_core::Register::of(
        &p,
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(1),
        }),
    );
    nle_store::save_register(&path, Some(&foreign)).unwrap();
    let register_before = std::fs::read(nle_store::register_path(&path)).unwrap();
    let project_before = std::fs::read(&path).unwrap();

    edit_delete(&mut app, &FakeMpv::new());

    assert!(
        app.message
            .contains("not saved: clipboard.json changed on disk (reloaded)"),
        "{}",
        app.message
    );
    assert_eq!(
        std::fs::read(nle_store::register_path(&path)).unwrap(),
        register_before,
        "the shell's register survived"
    );
    assert_eq!(
        std::fs::read(&path).unwrap(),
        project_before,
        "dd refused instead of saving with the shell's register"
    );
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

// The positive path: no foreign file, so a yank writes the register through
// `persist_register` and re-baselines the stamp.
#[test]
fn a_normal_yank_writes_the_register() {
    let path = temp_project_path("yank-register");
    watchable_project().save(&path).unwrap();
    let p = Project::load(&path).unwrap();
    let before = nle_core::Register::of(
        &p,
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(2),
        }),
    );
    nle_store::save_register(&path, Some(&before)).unwrap();
    let mut app = App::new(watchable_project(), path.clone());
    app.playhead = 1.0;
    let bytes_before = std::fs::read(nle_store::register_path(&path)).unwrap();

    let applied = run_action(
        &mut app,
        &FakeMpv::new(),
        &Action::Yank {
            track: 0,
            target: Target::At(1.0),
        },
    );

    assert!(applied, "a normal yank applies");
    assert_ne!(
        std::fs::read(nle_store::register_path(&path)).unwrap(),
        bytes_before,
        "the yank reached the sidecar"
    );
    assert!(
        !app.external_change(),
        "our own register save is not foreign"
    );
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

// `:add` imports through a probe (seconds of ffprobe) and saves the project
// before the paste. Re-stamping the register there would hide a `nile yank`
// that landed during the probe, and the paste's register write would replace
// it. Only the files the command wrote may be re-stamped.
#[test]
fn an_add_mid_probe_adopts_a_foreign_register() {
    use std::process::Command;

    let path = temp_project_path("add-register");
    let media = path.with_file_name("red.mp4");
    let status = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=320x240:r=30:d=1",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&media)
        .status()
        .expect("ffmpeg");
    assert!(status.success(), "generate test media");

    asset_project().save(&path).unwrap();
    let p = Project::load(&path).unwrap();
    let mut app = App::new(asset_project(), path.clone());
    // The shell yanks while the add is probing; the session has not read it.
    let foreign = nle_core::Register::of(
        &p,
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(4),
        }),
    );
    nle_store::save_register(&path, Some(&foreign)).unwrap();
    let bytes = std::fs::read(nle_store::register_path(&path)).unwrap();

    let msg = cmd(&mut app, &format!("add {}", media.display()));
    assert!(!msg.contains("failed"), "{msg}");
    assert_eq!(app.project.media.len(), 2, "the add imported the file");
    assert_eq!(
        std::fs::read(nle_store::register_path(&path)).unwrap(),
        bytes,
        "the shell's yank survived the probe save and the paste"
    );
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
    let _ = std::fs::remove_file(&media);
}

// A project save that rolls back must report the action as not applied, and
// the notice must name the actual project file (not a hardcoded `nile.json`).
#[test]
fn a_rolled_back_edit_reports_not_applied_and_names_the_project_file() {
    let path = temp_project_path("rollback-name");
    watchable_project().save(&path).unwrap();
    let mut app = App::new(watchable_project(), path.clone());

    // A shell wrote the project first; our split must be abandoned.
    let mut p = Project::load(&path).unwrap();
    p.set_playhead(2.0);
    p.save(&path).unwrap();
    let project_before = std::fs::read(&path).unwrap();

    let applied = run_action(
        &mut app,
        &FakeMpv::new(),
        &Action::Split { track: 0, at: 1.0 },
    );

    assert!(!applied, "a rolled-back edit is not applied");
    assert!(
        app.message.contains("t.json changed on disk (reloaded)"),
        "the notice names the real project file: {}",
        app.message
    );
    assert_eq!(
        std::fs::read(&path).unwrap(),
        project_before,
        "the shell's project survived"
    );
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

// A mode holds indices into the current state, so a foreign write waits
// for Normal instead of yanking the ground out from under it.
#[test]
fn watch_foreign_waits_for_a_mode_to_end() {
    let path = temp_project_path("watch-mode");
    watchable_project().save(&path).unwrap();
    let mut app = App::new(watchable_project(), path.clone());
    app.mode = Mode::Extend(ExtendState {
        track: 0,
        armed: Armed::Clip { id: 1, head: true },
        edge_pos: 0.0,
        ripple: false,
        lo: 0.0,
        hi: None,
        mat: None,
        preview_off: Seconds::from_integer(0),
        preview_speed: Seconds::from_integer(1),
    });
    let mut p = Project::load(&path).unwrap();
    p.set_playhead(2.0);
    p.save(&path).unwrap();

    assert!(
        !watch_foreign(&mut app),
        "no reload while a mode holds state"
    );
    assert!(app.reload_pending);
    app.mode = Mode::Normal;
    assert!(watch_foreign(&mut app), "applied once Normal");
    assert!(!app.reload_pending);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

// `:seek` moves the playhead and the stored cursor in one step, so a
// shell and the TUI share one position.
#[test]
fn seek_moves_the_playhead_and_persists_it() {
    let path = temp_project_path("seek");
    asset_project().save(&path).unwrap();
    let mut app = App::new(asset_project(), path.clone());
    app.loaded = true;
    assert_eq!(cmd(&mut app, "seek 2"), "playhead → 00:02:00");
    assert_eq!(app.playhead, 2.0);
    assert_eq!(
        Project::load(&path).unwrap().playhead,
        Seconds::from_integer(2)
    );
    // Past the end clamps onto the last frame, like every other seek.
    cmd(&mut app, "seek 999");
    assert_eq!(app.playhead, app.last_frame(), "not the end boundary");
    assert!(app.playhead < app.total());
    // An edit re-saves the cursor with the session position.
    cmd(&mut app, "seek 2");
    cmd(&mut app, "split");
    assert_eq!(
        Project::load(&path).unwrap().playhead,
        Seconds::from_integer(2)
    );
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

#[test]
fn sync_applies_grid_and_cut_snapping_while_playing() {
    let mut p = project();
    p.fps = Some(Seconds::new(30, 1));
    let mut app = App::new(p, temp_project_path("t"));
    app.sync(&PlaybackState {
        time_pos: Some(5.0 + 1.0 / 30.0),
        paused: false,
        file_loaded: true,
        ..Default::default()
    });
    assert_eq!(app.playhead, 5.0);
    app.sync(&PlaybackState {
        time_pos: Some(4.011),
        paused: false,
        file_loaded: true,
        ..Default::default()
    });
    assert_eq!(app.playhead, 4.0);
}

#[test]
fn a_stream_handoff_ignores_the_new_files_initial_zero() {
    let mut p = project();
    p.fps = Some(Seconds::new(30, 1));
    let mut app = App::new(p, temp_project_path("stream-handoff"));
    app.playhead = 5.0;
    app.stream_handoff = Some(5.0);
    // The cached EDL reports its initial 0 before the load seeks to the target.
    app.sync(&PlaybackState {
        time_pos: Some(0.0),
        paused: false,
        file_loaded: true,
        ..Default::default()
    });
    assert_eq!(
        app.playhead, 5.0,
        "the stale clock must not yank the playhead backward"
    );
    // The load lands at the target.
    app.sync(&PlaybackState {
        time_pos: Some(5.0),
        paused: false,
        file_loaded: true,
        ..Default::default()
    });
    assert_eq!(app.playhead, 5.0);
    assert!(
        app.stream_handoff.is_none(),
        "the handoff clears on landing"
    );

    // A pause lands as soon as the file is loaded, even before its seek.
    app.playhead = 6.0;
    app.stream_handoff = Some(6.0);
    app.sync(&PlaybackState {
        time_pos: Some(0.0),
        paused: true,
        file_loaded: true,
        ..Default::default()
    });
    assert_eq!(app.playhead, 6.0);
    assert!(app.stream_handoff.is_none());
}

#[test]
fn sync_ignores_mpv_positions_while_paused() {
    let mut p = project();
    p.fps = Some(Seconds::new(30, 1));
    let mut app = App::new(p, temp_project_path("t"));
    app.playhead = 2.0;
    app.sync(&PlaybackState {
        time_pos: Some(5.0 + 1.0 / 30.0),
        paused: true,
        file_loaded: true,
        ..Default::default()
    });
    assert_eq!(app.playhead, 2.0);
    app.sync(&PlaybackState {
        time_pos: Some(5.0 + 1.0 / 30.0),
        paused: false,
        file_loaded: true,
        ..Default::default()
    });
    assert_eq!(app.playhead, 5.0);
}

// While the extend preview plays, the playhead must stay within the
// armed range (a head can't run past the segment's end).
#[test]
fn sync_clamps_to_the_extend_range_while_playing() {
    let mut p = project();
    p.fps = Some(Seconds::new(30, 1));
    let mut app = App::new(p, temp_project_path("t"));
    app.mode = Mode::Extend(ExtendState {
        track: 0,
        armed: Armed::Clip { id: 1, head: true },
        edge_pos: 0.0,
        ripple: false,
        lo: -1.0,
        hi: Some(3.0),
        mat: None,
        preview_off: Seconds::from_integer(0),
        preview_speed: Seconds::from_integer(1),
    });
    app.sync(&PlaybackState {
        time_pos: Some(9.0),
        paused: false,
        file_loaded: true,
        ..Default::default()
    });
    assert_eq!(app.playhead, 3.0, "clamped at the segment end");
    app.sync(&PlaybackState {
        time_pos: Some(-5.0),
        paused: false,
        file_loaded: true,
        ..Default::default()
    });
    assert_eq!(app.playhead, -1.0, "clamped at the range start");
}

#[test]
fn frame_steps_move_one_frame_and_clamp() {
    let mut p = project();
    p.fps = Some(Seconds::new(30, 1));
    let mut app = App::new(p, temp_project_path("t"));
    app.step_playhead_by(1, 1);
    assert_eq!(app.playhead, 1.0 / 30.0);
    app.step_playhead_by(-1, 1);
    assert_eq!(app.playhead, 0.0);
    app.step_playhead_by(-1, 1);
    assert_eq!(app.playhead, 0.0, "clamped at the start");
    app.playhead = 1000.0;
    app.step_playhead_by(1, 1);
    assert_eq!(app.playhead, 209.0 / 30.0, "clamped at the last frame");
}

// An unsnapped end (an imported OTIO gap need not land on the grid) still
// ends at `dur - 1/fps`: a frame step must stop on that last frame, not on
// `ceil(dur * fps) - 1`, which is a frame past it.
#[test]
fn an_off_grid_end_stops_at_the_last_frame() {
    let mut p = project();
    p.fps = Some(Seconds::new(30, 1));
    p.timeline
        .video_track_mut()
        .unwrap()
        .segments
        .push(TimelineSegment::Gap(TimelineGap {
            duration: Seconds::new(1, 100),
        }));
    let mut app = App::new(p, temp_project_path("offgrid"));
    for _ in 0..1000 {
        app.step_playhead_by(1, 1);
    }
    // `dur - 1/fps` is not on the grid here, so the last reachable frame is
    // the greatest one at or below it (209 of 6.9767 s at 30 fps).
    assert!(
        app.playhead <= app.last_frame() + 1e-9,
        "stepped to {} past the last frame {}",
        app.playhead,
        app.last_frame()
    );
    let want = (app.last_frame() * 30.0).floor() / 30.0;
    assert!(
        (app.playhead - want).abs() < 1e-9,
        "stopped at {} but the last grid frame is {want}",
        app.playhead
    );
}

#[test]
fn switching_track_keeps_the_composite_monitor() {
    let mut p = asset_project();
    p.timeline.add_track(TrackKind::Audio);
    let mut app = App::new(p, temp_project_path("track-switch"));
    let fake = FakeMpv::new();
    set_active_track(&mut app, 1);
    assert_eq!(app.active(), 1);
    assert!(app.message.contains("a1"), "{}", app.message);
    // The monitor plays the composite of all video tracks, so switching
    // the edit target does not disturb it.
    assert!(
        fake.calls().is_empty(),
        "no monitor reload: {:?}",
        fake.calls()
    );
}

// The continuous audio master is not a video source, so the preview hand-off
// must call `load_with_audio`: a plain `load` silently drops the audible mix.
#[test]
fn a_preview_passes_the_built_audio_master_to_mpv() {
    use super::super::jobs::{PreviewJob, PreviewMsg};
    use crate::preview::PreviewBuild;

    let fake = FakeMpv::new();
    let mut app = App::new(watchable_project(), temp_project_path("audio-master"));
    let (tx, rx) = std::sync::mpsc::channel();
    app.preview = Some(PreviewJob {
        rx,
        cancel: Default::default(),
        started: std::time::Instant::now(),
    });
    app.preview_progress = Some(PreviewProgress::default());
    app.playhead = 1.5;
    let audio = PathBuf::from("/cache/audio/project.mka");
    tx.send(PreviewMsg::Done(Ok(PreviewBuild {
        url: "edl://audible".into(),
        audio: Some(audio.clone()),
        needs_proxy: true,
    })))
    .unwrap();
    poll_preview(&mut app, &fake);
    assert_eq!(
        fake.calls(),
        vec![Call::LoadWithAudio(
            "edl://audible".into(),
            Some(1.5),
            Some(audio)
        )],
        "the audio master belongs in the hand-off"
    );
}

// POOL's main clock is the asset clock, matching the strip marker; the
// project cursor is restored when the pool closes.
#[test]
fn the_pool_status_shows_the_asset_clock() {
    let mut app = App::new(asset_project(), temp_project_path("t"));
    app.playhead = 1.5;
    open_pool_mode(&mut app, 0);
    set_pool_pos(&mut app, 4.0);
    let text = status_row(&app);
    let fps = Seconds::new(30, 1);
    assert!(text.contains("POOL"), "{text}");
    assert!(
        text.contains(&fmt_timecode(4.0, Some(&fps))),
        "asset clock: {text}"
    );
    assert!(!text.contains("pool "), "no split label: {text}");
}

#[test]
fn transport_records_monitor_calls() {
    let mut app = App::new(asset_project(), temp_project_path("t"));
    app.loaded = true;
    let fake = FakeMpv::new();

    handle_key(&mut app, &fake, key('l'));
    assert_eq!(app.playhead, 1.0);
    assert_eq!(fake.calls(), vec![Call::SeekRel(1.0)]);

    // A count multiplies the seek.
    handle_key(&mut app, &fake, key('3'));
    handle_key(&mut app, &fake, key('l'));
    assert_eq!(app.playhead, 4.0);
    assert_eq!(fake.calls().last(), Some(&Call::SeekRel(3.0)));

    handle_key(&mut app, &fake, key('f'));
    let want = 4.0 + 1.0 / 30.0;
    assert!((app.playhead - want).abs() < 1e-9);
    // f/F move the monitor to the model frame on the project grid (an
    // absolute seek), never mpv's source-rate `frame_step`.
    match fake.calls().last() {
        Some(Call::SeekAbs(t)) => assert!((t - (want + 0.004)).abs() < 1e-9),
        other => panic!("f must seek the monitor to the model frame, got {other:?}"),
    }
}

/// Between `start_stream` and `poll_stream` loading the URL, mpv is still on
/// the cached EDL and reports absolute timeline time; adding `stream_offset`
/// there would double it.
#[test]
fn a_starting_stream_does_not_double_the_old_edls_clock() {
    let mut p = project();
    p.fps = Some(Seconds::new(30, 1));
    let mut app = App::new(p, temp_project_path("stream-start"));
    app.stream_offset = Some(5.0);
    app.stream_loaded = false;
    app.sync(&PlaybackState {
        time_pos: Some(6.0),
        paused: false,
        file_loaded: true,
        ..Default::default()
    });
    assert_eq!(app.playhead, 6.0, "the old EDL clock is timeline time");

    app.stream_loaded = true;
    app.sync(&PlaybackState {
        time_pos: Some(1.0),
        paused: false,
        file_loaded: true,
        ..Default::default()
    });
    assert_eq!(app.playhead, 6.0, "the stream's zero maps to the offset");
}
