use super::*;

#[test]
fn an_add_with_a_stale_history_sidecar_leaves_the_project_untouched() {
    use std::process::Command;

    let path = temp_project_path("add-stale-history");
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

    watchable_project().save(&path).unwrap();
    let mut app = App::new(watchable_project(), path.clone());
    let sidecar = nle_core::Histories::sidecar_path(&path);
    std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
    nle_core::Histories::default()
        .save(&sidecar)
        .expect("foreign history sidecar");
    let project_before = std::fs::read(&path).unwrap();
    let media_before = app.project.media.len();

    let msg = cmd(&mut app, &format!("add {}", media.display()));
    assert!(msg.contains("changed on disk"), "{msg}");
    assert_eq!(
        std::fs::read(&path).unwrap(),
        project_before,
        "the stale history refused the project write"
    );
    assert_eq!(
        app.project.media.len(),
        media_before,
        "the refused add did not leave an in-memory import behind"
    );
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&sidecar);
    let _ = std::fs::remove_file(nle_store::register_path(&path));
    let _ = std::fs::remove_file(&media);
}

#[test]
fn refused_add_restores_sequence_settings_and_redo_state() {
    use std::process::Command;

    let path = temp_project_path("add-refused-restores");
    let media = path.with_file_name("green.mp4");
    let status = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=green:s=320x240:r=30:d=1",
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

    // A project with no fps/video yet, a transition, and a populated redo
    // stack. The paste preflight refuses inside the transition after
    // `stage_clip` has imported the asset and set sequence settings.
    let mut p = blend_pair();
    p.fps = None;
    p.video = None;
    p.save(&path).expect("seed project");
    let mut app = App::new(p, path.clone());
    app.playhead = 2.5;
    app.project
        .apply_action(
            &nle_core::Action::TrackAdd {
                kind: TrackKind::Audio,
            },
            0.0,
        )
        .expect("seed edit");
    app.project
        .apply_action(&nle_core::Action::Undo, 0.0)
        .expect("seed redo");
    let before_project = app.project.project().clone();
    let before_histories = app.project.histories().expect("direct").state();

    let msg = cmd(&mut app, &format!("add {} --at 2.5", media.display()));
    assert!(msg.contains("add failed:"), "{msg}");
    assert!(msg.contains("transition"), "{msg}");
    assert_eq!(app.project.project(), &before_project);
    assert_eq!(app.project.project().fps, None);
    assert_eq!(app.project.project().video, None);
    assert_eq!(
        app.project.histories().expect("direct").state(),
        before_histories,
        "history and its redo stack were restored exactly"
    );
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
    let _ = std::fs::remove_file(&media);
}

#[test]
fn failed_audio_save_rebaselines_seen_for_next_edit() {
    let path = temp_project_path("audio-failed-resync");
    watchable_project().save(&path).unwrap();
    let mut app = App::new(watchable_project(), path.clone());
    let state = nle_store::state::state_dir(&path);
    std::fs::create_dir_all(state.parent().unwrap()).unwrap();
    std::fs::write(&state, b"not a directory").expect("block state dir");

    let failed = cmd(&mut app, "sequence audio --normalize");
    assert!(failed.contains("audio failed:"), "{failed}");
    assert!(
        !app.external_change(),
        "our own rolled-back project is not a foreign write"
    );

    std::fs::remove_file(&state).expect("remove state blocker");
    let next = cmd(&mut app, "sequence preset 1 max");
    assert!(next.contains("preset max"), "{next}");
    assert_eq!(
        Project::load(&path).expect("reload").export_preset,
        nle_core::ExportPreset::Max,
        "the next edit persisted instead of being discarded as foreign"
    );
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

#[test]
fn failed_edit_save_leaves_memory_matching_disk_on_next_playhead_save() {
    let path = temp_project_path("failed-edit-playhead");
    watchable_project().save(&path).unwrap();
    let mut app = App::new(watchable_project(), path.clone());
    let before_bytes = std::fs::read(&path).unwrap();
    let before = Project::load(&path).unwrap();
    let state = nle_store::state::state_dir(&path);
    std::fs::create_dir_all(state.parent().unwrap()).unwrap();
    std::fs::write(&state, b"not a directory").expect("block state dir");

    let failed = cmd(&mut app, "split --at 1");
    assert!(failed.contains("save failed:"), "{failed}");
    assert_eq!(
        app.project.project(),
        &before,
        "the failed edit was rolled back in memory"
    );
    assert_eq!(std::fs::read(&path).unwrap(), before_bytes);

    std::fs::remove_file(&state).expect("remove state blocker");
    app.playhead = 2.0;
    assert!(persist_playhead(&mut app).unwrap());
    let disk = Project::load(&path).expect("reload");
    assert_eq!(
        app.project.project(),
        &disk,
        "the playhead-only save writes the same clean project as memory"
    );
    assert!(
        !nle_core::Histories::sidecar_path(&path).exists(),
        "the playhead-only save did not create a project-only history sidecar"
    );
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

#[test]
fn playhead_save_persists_clamped_history_sidecar() {
    let path = temp_project_path("playhead-clamped-history");
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let (asset, _) = p
        .add_asset(
            "/media/red.mp4".into(),
            nle_core::testing::probe_video("10"),
        )
        .unwrap();
    p.timeline.video_track_mut().unwrap().segments = vec![TimelineSegment::Clip(nle_core::Clip {
        id: 1,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::new(301, 100),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })];
    p.save(&path).unwrap();

    let mut doc = nle_core::Document::new(Project::load(&path).unwrap());
    doc.edit(
        &nle_core::Action::Split { track: 0, at: 1.0 },
        0.0,
        &mut None,
    )
    .unwrap();
    doc.undo().unwrap();
    // The sidecar records the raw off-grid before state; the project file is
    // still the off-grid source the undo restored.
    doc.save_history(&path).unwrap();

    let mut app = App::with_session(Session::load(&path).unwrap());
    app.playhead = 1.0;
    assert!(persist_playhead(&mut app).unwrap());
    let disk = Project::load(&path).unwrap();
    let TimelineSegment::Clip(clip) = &disk.timeline.video_track().unwrap().segments[0] else {
        panic!("expected clip");
    };
    assert_eq!(clip.asset_out, Seconds::from_integer(3), "project clamped");

    let mut reopened = Session::load(&path).unwrap();
    reopened
        .apply_action(&nle_core::Action::Redo, 0.0)
        .expect("redo matches the clamped sidecar snapshot");
    reopened
        .apply_action(&nle_core::Action::Undo, 0.0)
        .expect("undo still applies after redo");
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
}

#[test]
fn failed_sequence_switch_save_restores_app_sequence_state() {
    let path = temp_project_path("failed-seq-switch");
    let mut p = watchable_project();
    p.timeline.add_track(TrackKind::Audio);
    let second = p
        .add_sequence("Second", Some(Seconds::new(30, 1)), None)
        .expect("second sequence");
    p.save(&path).unwrap();
    let mut app = App::new(p, path.clone());
    app.active_track = 1;
    app.playhead = 2.0;
    app.timeline_view.zoom = 4.0;
    app.timeline_view.start = 1.0;
    let view_before = app.timeline_view;
    let state = nle_store::state::state_dir(&path);
    std::fs::create_dir_all(state.parent().unwrap()).unwrap();
    std::fs::write(&state, b"not a directory").expect("block state dir");

    let notice = cmd(&mut app, &format!("sequence {second}"));
    assert!(notice.contains("save failed:"), "{notice}");
    assert_eq!(app.project.active_id(), 1, "the failed switch rolled back");
    assert_eq!(app.active_track, 1, "the old track selection returned");
    assert_eq!(app.playhead, 2.0, "the old live cursor returned");
    assert_eq!(app.timeline_view, view_before, "the old viewport returned");
    assert!(!app.external_change(), "the rolled-back project is ours");
    std::fs::remove_file(&state).expect("remove state blocker");
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

#[test]
fn failed_edit_save_preserves_annotation_checks() {
    let path = temp_project_path("failed-edit-checks");
    watchable_project().save(&path).unwrap();
    let mut app = App::new(watchable_project(), path.clone());
    app.checks.entry(1).or_default().insert(
        7,
        CheckMark {
            result: nle_core::expect::CheckResult::Pass,
            start: 0.0,
        },
    );
    let checks_before = app.checks.clone();
    let state = nle_store::state::state_dir(&path);
    std::fs::create_dir_all(state.parent().unwrap()).unwrap();
    std::fs::write(&state, b"not a directory").expect("block state dir");

    let failed = cmd(&mut app, "split --at 1");
    assert!(failed.contains("save failed:"), "{failed}");
    assert_eq!(
        app.checks, checks_before,
        "a rolled-back edit keeps the sequence's annotation verdicts"
    );
    std::fs::remove_file(&state).expect("remove state blocker");
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

#[test]
fn failed_foreign_reload_drops_annotation_checks() {
    let path = temp_project_path("failed-foreign-reload-checks");
    watchable_project().save(&path).unwrap();
    let mut app = App::new(watchable_project(), path.clone());
    app.checks.entry(1).or_default().insert(
        7,
        CheckMark {
            result: nle_core::expect::CheckResult::Pass,
            start: 0.0,
        },
    );
    // Removing the project makes the foreign reload fail; the applied edit
    // stays in memory, so its pre-edit verdicts must no longer be trusted.
    std::fs::remove_file(&path).unwrap();

    let msg = cmd(&mut app, "split --at 1");
    assert!(msg.contains("reload failed:"), "{msg}");
    assert!(
        app.checks.get(&1).is_none_or(|checks| checks.is_empty()),
        "a retained in-memory edit drops its sequence checks: {:?}",
        app.checks
    );
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

#[test]
fn persist_and_refresh_refuses_a_stale_history_before_writing_the_project() {
    let path = temp_project_path("persist-stale-history");
    watchable_project().save(&path).unwrap();
    let mut app = App::new(watchable_project(), path.clone());
    app.playhead = 2.0;
    let sidecar = nle_core::Histories::sidecar_path(&path);
    std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
    nle_core::Histories::default()
        .save(&sidecar)
        .expect("foreign history sidecar");
    let project_before = std::fs::read(&path).unwrap();

    assert!(
        !super::super::actions::persist_and_refresh(&mut app, &FakeMpv::new()),
        "a stale history refuses the save"
    );
    assert_eq!(
        std::fs::read(&path).unwrap(),
        project_before,
        "the project was not written under a stale history sidecar"
    );
    assert!(
        app.message.contains("history.json changed on disk"),
        "{}",
        app.message
    );
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&sidecar);
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

#[test]
fn idle_flush_persists_after_transport_moves_stop() {
    use std::time::{Duration, Instant};
    let path = temp_project_path("idle-flush");
    asset_project().save(&path).unwrap();
    let mut app = App::new(asset_project(), path.clone());
    app.loaded = true;
    let mut last_live = app.playhead;
    let mut moving = None;
    let idle = Duration::from_millis(50);
    let t0 = Instant::now();
    // A transport move (or seek) changes the live cursor once; the stored
    // cursor still holds the old frame.
    app.playhead = 1.0;
    assert!(!super::super::run::playhead_flush_due(
        &app,
        &mut last_live,
        &mut moving,
        t0,
        idle
    ));
    assert!(moving.is_some());
    // Still on the same live frame: no flush until idle elapses.
    assert!(!super::super::run::playhead_flush_due(
        &app,
        &mut last_live,
        &mut moving,
        t0 + Duration::from_millis(10),
        idle
    ));
    // In extend mode the flush is held even when idle.
    app.mode = Mode::Extend(ExtendState {
        track: 0,
        armed: nle_core::Armed::Clip { id: 1, head: false },
        edge_pos: 3.0,
        ripple: false,
        lo: 0.0,
        hi: Some(9.0),
        mat: None,
        preview_off: Seconds::from_integer(-1),
        preview_speed: Seconds::from_integer(1),
    });
    assert!(!super::super::run::playhead_flush_due(
        &app,
        &mut last_live,
        &mut moving,
        t0 + idle,
        idle
    ));
    app.mode = Mode::Normal;
    assert!(super::super::run::playhead_flush_due(
        &app,
        &mut last_live,
        &mut moving,
        t0 + idle,
        idle
    ));
    persist_playhead(&mut app).unwrap();
    assert_eq!(
        Project::load(&path).unwrap().playhead,
        nle_core::Seconds::from_integer(1),
        "the idle flush persisted the moved cursor"
    );
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}
