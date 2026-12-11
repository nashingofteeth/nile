use super::super::jobs::PreviewMsg;
use super::super::keys::handle_key;
use super::super::keys::pool::{
    close_pool_at, insert_from_pool, load_pool_preview, pool_last_frame, pool_step_target,
    pool_strip_active,
};
use super::super::motion::secs;
use super::*;
use nle_core::edit;
use nle_core::time::Seconds;
use nle_core::time::frame_to_secs;
use nle_core::{Project, frame_of};

// Media pool: an asset used by a clip can't be removed; an unused one
// goes. Insert-from-pool is the shared ripple path (tested in core).
#[test]
fn media_pool_guarded_removal() {
    let mut p = asset_project();
    let (spare, _) = p
        .add_asset(
            "/media/spare.mp4".into(),
            RawProbe {
                streams: vec![RawStream {
                    index: 0,
                    codec_type: Some("video".into()),
                    codec_name: Some("h264".into()),
                    width: Some(320),
                    height: Some(240),
                    r_frame_rate: Some("30/1".into()),
                    ..Default::default()
                }],
                format: RawFormat {
                    format_name: "mp4".into(),
                    duration: Some("5".into()),
                    ..Default::default()
                },
            },
        )
        .expect("asset");
    // Insert the spare as a clip (core path), then it's in use.
    let snapshot = TimelineSegment::Clip(Clip {
        id: 0,
        asset: spare,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(5),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    });
    let batch = edit::paste_ripple(&p, &snapshot, 0.0).unwrap();
    p.timeline = {
        let mut q = p.clone();
        edit::History::default().apply(&mut q, batch, 0).unwrap();
        q.timeline.clone()
    };
    assert_eq!(p.asset_usage(spare).len(), 1);
    assert!(p.remove_asset(spare).is_err(), "in use → refused");

    // An unused import removes cleanly.
    let (free, _) = p
        .add_asset(
            "/media/free.mp4".into(),
            p.asset(spare).unwrap().probe.clone(),
        )
        .expect("asset");
    assert!(free != spare);
    assert!(p.remove_asset(free).is_ok());
}

// Inserting an asset from the pool is recorded in history and undoes.
#[test]
fn media_pool_insert_is_undoable() {
    let mut app = App::new(asset_project(), temp_project_path("t"));
    app.playhead = 0.0;
    open_pool_mode(&mut app, 0); // first asset
    let end_before = app.project.timeline.end();

    // Same call insert_from_pool makes, minus the player hook.
    let snapshot = TimelineSegment::Clip(Clip {
        id: 0,
        asset: app.project.media[0].id,
        asset_in: Seconds::from_integer(0),
        asset_out: app.project.media[0].duration().unwrap(),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    });
    let batch = edit::paste_ripple(&app.project, &snapshot, app.playhead).unwrap();
    let frame = frame_of(app.project.fps.as_ref(), 0.0);
    app.project.apply(batch, frame).unwrap();
    assert!(
        app.project.timeline.end() > end_before,
        "insert grew the timeline"
    );

    let outcome = app.project.undo().unwrap();
    assert_eq!(
        app.project.timeline.end(),
        end_before,
        "undo removed the insert"
    );
    assert_eq!(
        frame_to_secs(app.project.fps.as_ref(), outcome.playhead),
        0.0
    );
}

// Inserting from the pool leaves it: the monitor goes back to the timeline
// instead of staying on the raw asset.
#[test]
fn pool_insert_exits_pool_mode() {
    let mut app = App::new(asset_project(), temp_project_path("pool-insert-exit"));
    app.playhead = 0.0;
    open_pool_mode(&mut app, 0);
    let fake = FakeMpv::new();
    let end_before = app.project.timeline.end();

    insert_from_pool(&mut app, &fake);

    assert!(!is_pool(&app), "inserting returns to the timeline");
    assert!(app.project.timeline.end() > end_before, "the clip landed");
    assert_eq!(app.message, "timeline");
}

// An explicit landing position wins over the pool's remembered resume.
#[test]
fn close_pool_at_keeps_the_landing_position() {
    let mut app = App::new(asset_project(), temp_project_path("t"));
    app.playhead = 5.0;
    open_pool_mode(&mut app, 0);
    close_pool_at(&mut app, &FakeMpv::new(), 5.0);
    assert!(!is_pool(&app));
    assert!((app.playhead - 5.0).abs() < 1e-9);
}

// Leaving the pool is asynchronous: the mode flips to Normal immediately,
// but mpv is still reporting the pooled file until the EDL reload lands.
// That clock must not move the timeline playhead.
#[test]
fn sync_ignores_the_pooled_clock_after_leaving_the_pool() {
    let mut app = App::new(asset_project(), temp_project_path("t"));
    open_pool_mode(&mut app, 0);
    load_pool_preview(&mut app, &FakeMpv::new());
    assert!(app.pool_on_monitor);

    close_pool_at(&mut app, &FakeMpv::new(), 6.0);
    assert!(!is_pool(&app));
    assert!(
        app.pool_on_monitor,
        "still on the raw file until the EDL loads"
    );

    // `poll_preview` records the landing before it loads the EDL.
    app.pool_handoff = Some(6.0);

    // The old pooled clock still reports its end (and duration). Even
    // though 2.9667 would snap to the cut at 3.0, it must be ignored.
    let pooled = PlaybackState {
        time_pos: Some(2.9667),
        paused: false,
        file_loaded: true,
        duration: Some(3.0),
        ..Default::default()
    };
    app.sync(&pooled);
    assert_eq!(
        app.playhead, 6.0,
        "the pooled clock must not move the playhead"
    );

    // Once the EDL reports the landing/duration, its clock drives again.
    let edl = PlaybackState {
        time_pos: Some(6.0),
        paused: false,
        file_loaded: true,
        duration: Some(7.0),
        ..Default::default()
    };
    app.sync(&edl);
    assert_eq!(app.playhead, 6.0);
    assert!(!app.pool_on_monitor);
    assert!(app.pool_handoff.is_none());

    let raw = PlaybackState {
        time_pos: Some(2.5),
        paused: false,
        file_loaded: true,
        duration: Some(7.0),
        ..Default::default()
    };
    app.sync(&raw);
    assert!((app.playhead - 2.5).abs() < 1e-9);
}

// Opening and closing the pool is a mode change, not an edit: the timeline
// cursor stays where it was both ways (opening remembers it, closing
// restores it), so a pool visit cannot lose the edit position.
#[test]
fn toggling_the_pool_leaves_the_timeline_playhead_put() {
    let mut app = App::new(asset_project(), temp_project_path("t"));
    app.playhead = 1.5;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('m'));
    assert!(is_pool(&app), "{}", app.message);
    assert_eq!(app.playhead, 1.5, "opening the pool keeps the cursor");
    handle_key(&mut app, &fake, key('m'));
    assert!(!is_pool(&app), "{}", app.message);
    assert_eq!(app.playhead, 1.5, "closing the pool restores the cursor");
}

// A pool playthrough must not move the timeline cursor: the pool has its
// own clock, and EOF only ends the preview. The pre-pool playhead (and the
// pool's remembered resume) stay put.
#[test]
fn pool_eof_keeps_the_timeline_playhead() {
    let mut app = App::new(asset_project(), temp_project_path("t")); // 30 fps
    app.playhead = 1.5;
    open_pool_mode(&mut app, 0); // resume = the pre-pool position
    let before = app.playhead;
    let eof = PlaybackState {
        paused: true,
        file_loaded: true,
        eof: true,
        ..Default::default()
    };

    app.sync(&eof);
    assert_eq!(app.playhead, before, "the timeline cursor stays put");
    assert_eq!(pool_resume(&app), before, "and so does its resume");
    assert!(
        pool_strip_active(&app),
        "the asset stays in the timeline panel at EOF"
    );

    // A second EOF tick is still a no-op.
    app.sync(&eof);
    assert_eq!(app.playhead, before);
    assert_eq!(pool_resume(&app), before);
}

// Inserting a 6.006 s asset uses a whole-frame duration, so no
// sub-frame stump is produced.
#[test]
fn pool_insert_uses_whole_frames() {
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    p.add_asset(
        "/media/blue.mp4".into(),
        RawProbe {
            streams: vec![RawStream {
                index: 0,
                codec_type: Some("video".into()),
                codec_name: Some("h264".into()),
                width: Some(320),
                height: Some(240),
                r_frame_rate: Some("30/1".into()),
                ..Default::default()
            }],
            format: RawFormat {
                format_name: "mp4".into(),
                duration: Some("6.006".into()),
                ..Default::default()
            },
        },
    )
    .expect("asset");
    let mut app = App::new(p, temp_project_path("t"));
    // Mirror insert_from_pool's whole-frame math.
    let d = app.project.media[0].duration().unwrap();
    let fps = app.project.fps.unwrap();
    let frames = (secs(&d) * secs(&fps)).floor().max(1.0) as i64;
    let whole = Seconds::new(frames, 1) / fps;
    assert_eq!(
        whole,
        Seconds::new(180, 30),
        "6.006 floored to 180 frames (6.0 s)"
    );
    let snapshot = TimelineSegment::Clip(Clip {
        id: 0,
        asset: 1,
        asset_in: Seconds::from_integer(0),
        asset_out: whole,
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    });
    let batch = edit::paste_ripple(&app.project, &snapshot, 0.0).unwrap();
    app.project.apply(batch, 0).unwrap();
    // No zero-length or sub-frame segment created.
    for s in &app.project.timeline.video_track().unwrap().segments {
        assert!(s.duration() > Seconds::from_integer(0));
    }
}

// Frame steps advance on the asset's grid and clamp to its last frame.
#[test]
fn pool_step_moves_one_frame_and_clamps() {
    let mut app = App::new(asset_project(), temp_project_path("t"));
    open_pool_mode(&mut app, 0);
    let fps = app.project.media[0].fps().unwrap();
    let f = secs(&fps);
    set_pool_pos(&mut app, 0.0);
    // Three forward steps land exactly 3 frames in (snapped, no drift).
    for _ in 0..3 {
        let (t, _) = pool_step_target(&app, 1);
        set_pool_pos(&mut app, t);
    }
    assert!((pool_pos(&app) - 3.0 / f).abs() < 1e-9);
    // Back two → one frame in.
    let (t, _) = pool_step_target(&app, -1);
    set_pool_pos(&mut app, t);
    let (t, _) = pool_step_target(&app, -1);
    assert!((t - 1.0 / f).abs() < 1e-9);
    // Clamps at 0 and at the last frame.
    let (t0, _) = pool_step_target(&app, -99);
    assert_eq!(t0, 0.0);
    let last = pool_last_frame(&app, 10.0);
    set_pool_pos(&mut app, last);
    let (tl, _) = pool_step_target(&app, 99);
    assert!((tl - last).abs() < 1e-9, "clamped to the last frame");
}

// `J`/`K` step the preview between cached keyframe timestamps. A keyframe
// under the playhead is skipped so repeated presses always advance.
#[test]
fn pool_keyframes_step_forward_and_back() {
    let mut app = App::new(asset_project(), temp_project_path("pool-keyframes"));
    app.loaded = true;
    open_pool_mode(&mut app, 0);
    app.keyframes
        .insert(app.project.media[0].id, vec![0.0, 2.0, 5.0, 9.0]);

    let fake = FakeMpv::new();
    set_pool_pos(&mut app, 3.0);
    handle_key(&mut app, &fake, key('J'));
    assert_eq!(pool_pos(&app), 5.0);
    assert_eq!(fake.calls(), vec![Call::SeekAbs(5.0)]);
    assert_eq!(app.message, "keyframe 3/4");

    // Already on 5.0: the next press lands on 9.0, not 5.0 again.
    handle_key(&mut app, &fake, key('J'));
    assert_eq!(pool_pos(&app), 9.0);

    handle_key(&mut app, &fake, key('K'));
    assert_eq!(pool_pos(&app), 5.0);
    handle_key(&mut app, &fake, key('K'));
    assert_eq!(pool_pos(&app), 2.0);
    handle_key(&mut app, &fake, key('K'));
    assert_eq!(pool_pos(&app), 0.0);
}

// At the ends of the keyframe list the preview stays put and says why.
#[test]
fn pool_keyframes_report_when_there_is_no_next_or_previous() {
    let mut app = App::new(asset_project(), temp_project_path("pool-keyframes-end"));
    app.loaded = true;
    open_pool_mode(&mut app, 0);
    app.keyframes
        .insert(app.project.media[0].id, vec![0.0, 2.0, 5.0]);

    let fake = FakeMpv::new();
    set_pool_pos(&mut app, 5.0);
    handle_key(&mut app, &fake, key('J'));
    assert_eq!(pool_pos(&app), 5.0);
    assert!(fake.calls().is_empty());
    assert!(app.message.contains("no next"));

    set_pool_pos(&mut app, 0.0);
    handle_key(&mut app, &fake, key('K'));
    assert_eq!(pool_pos(&app), 0.0);
    assert!(app.message.contains("no previous"));
}

// The pool clock's last frame is one frame before the asset duration.
#[test]
fn pool_last_frame_is_one_before_duration() {
    let app = App::new(asset_project(), temp_project_path("t"));
    // 30 fps, 10 s asset → last frame at 10 - 1/30.
    assert!((pool_last_frame(&app, 10.0) - (10.0 - 1.0 / 30.0)).abs() < 1e-9);
}

// The pool's `gg`: a lone `g` only arms the sequence; the second seeks.
#[test]
fn pool_gg_waits_for_the_second_key() {
    let mut app = App::new(asset_project(), temp_project_path("t"));
    app.loaded = true;
    open_pool_mode(&mut app, 0);
    let fake = FakeMpv::new();

    handle_key(&mut app, &fake, key('g'));
    assert!(fake.calls().is_empty(), "a lone g must not seek");
    handle_key(&mut app, &fake, key('g'));
    assert_eq!(fake.calls(), vec![Call::SeekAbs(0.0)]);
}

// Pool space: restart at EOF, otherwise toggle.
#[test]
fn pool_space_restarts_at_eof_else_toggles() {
    let mut app = App::new(asset_project(), temp_project_path("t"));
    app.loaded = true;
    open_pool_mode(&mut app, 0);

    let fake = FakeMpv::new();
    app.eof = false;
    handle_key(&mut app, &fake, key(' '));
    assert_eq!(fake.calls(), vec![Call::TogglePause]);

    let fake = FakeMpv::new();
    app.eof = true;
    handle_key(&mut app, &fake, key(' '));
    assert_eq!(
        fake.calls(),
        vec![Call::SeekAbs(0.0), Call::SetPause(false)]
    );
    assert_eq!(pool_pos(&app), 0.0);
}

// Undo while the pool is open must keep the pool preview (not kick the
// monitor to the timeline EDL).
#[test]
fn pool_undo_keeps_the_pool_preview() {
    let mut app = App::new(asset_project(), temp_project_path("pool-undo"));
    app.playhead = 1.0;
    let batch = edit::trim_in_ripple(&app.project, app.playhead).unwrap();
    let frame = frame_of(app.project.fps.as_ref(), app.playhead);
    app.project.apply(batch, frame).unwrap();
    app.loaded = true;
    open_pool_mode(&mut app, 0);

    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('u'));
    assert!(!app.project.can_undo(), "the trim was undone");
    assert!(is_pool(&app), "still in the pool");
    match fake.calls().last() {
        Some(Call::Load(url, _)) => assert!(url.ends_with("red.mp4"), "{url}"),
        other => panic!("expected a pool reload, got {other:?}"),
    }
}

// Removing a pooled asset is recorded and undoable, and the preview
// follows the new selection.
#[test]
fn pool_remove_is_undoable() {
    let mut p = asset_project();
    let (spare, _) = p
        .add_asset("/media/spare.mp4".into(), p.asset(1).unwrap().probe.clone())
        .expect("asset");
    let mut app = App::new(p, temp_project_path("pool-remove"));
    app.loaded = true;
    open_pool_mode(&mut app, 1); // the spare row
    let fake = FakeMpv::new();

    handle_key(&mut app, &fake, key('d'));
    assert_eq!(app.project.media.len(), 1, "spare removed");
    assert!(app.project.can_undo());
    assert!(is_pool(&app), "still in the pool");
    assert!(
        matches!(fake.calls().last(), Some(Call::Load(url, _)) if url.ends_with("red.mp4")),
        "preview moved to the remaining asset: {:?}",
        fake.calls()
    );

    handle_key(&mut app, &fake, key('u'));
    assert_eq!(app.project.media.len(), 2, "undo restored the spare");
    assert!(app.project.asset(spare).is_some());
}

// A pool always hands the timeline back paused at the pre-pool cursor:
// mpv reports pause=false at EOF, so the EDL must not load playing.
#[test]
fn a_pool_close_pauses_at_the_landing() {
    let fake = FakeMpv::new();
    let mut app = App::new(asset_project(), temp_project_path("t"));
    app.paused = false; // even a playing timeline is paused on hand-back
    open_pool_mode(&mut app, 0);
    close_pool_at(&mut app, &fake, 1.0);
    assert_eq!(app.pending_pause, Some(true));
    assert!(
        fake.calls()
            .iter()
            .any(|c| matches!(c, Call::SetPause(true))),
        "pause before the EDL loads: {:?}",
        fake.calls()
    );

    let (tx, rx) = std::sync::mpsc::channel();
    app.preview = Some(PreviewJob::for_test(rx));
    tx.send(PreviewMsg::Done(Ok("edl://timeline".into())))
        .unwrap();
    poll_preview(&mut app, &fake);
    assert_eq!(
        fake.calls()
            .iter()
            .filter(|c| matches!(c, Call::SetPause(true)))
            .count(),
        2,
        "and again on the new file: {:?}",
        fake.calls()
    );
    assert_eq!(app.pending_pause, None);
}

// Leaving the pool records the landing; the old pooled clock stays
// ignored until the EDL is actually the monitor's file.
#[test]
fn poll_preview_records_the_pool_landing() {
    let fake = FakeMpv::new();
    let mut app = App::new(asset_project(), temp_project_path("t"));
    app.playhead = 2.0;
    app.pool_on_monitor = true;
    let (tx, rx) = std::sync::mpsc::channel();
    app.preview = Some(PreviewJob::for_test(rx));
    tx.send(PreviewMsg::Done(Ok("edl://timeline".into())))
        .unwrap();
    poll_preview(&mut app, &fake);
    assert!(app.pool_on_monitor, "still ignores the pooled clock");
    assert_eq!(app.pool_handoff, Some(2.0));
    assert_eq!(
        fake.calls(),
        vec![Call::Load("edl://timeline".into(), Some(2.0))]
    );
}

// While the pool owns the monitor, a finished timeline build must not
// replace the asset preview.
#[test]
fn a_preview_finishing_in_the_pool_does_not_steal_the_monitor() {
    let fake = FakeMpv::new();
    let mut app = App::new(asset_project(), temp_project_path("t"));
    open_pool_mode(&mut app, 0);
    let (tx, rx) = std::sync::mpsc::channel();
    app.preview = Some(PreviewJob::for_test(rx));
    tx.send(PreviewMsg::Done(Ok("edl://timeline".into())))
        .unwrap();
    poll_preview(&mut app, &fake);
    assert!(fake.calls().is_empty(), "the pool asset stays");
    assert!(app.preview.is_none());
}

// In the pool the pooled asset legitimately owns the monitor, so a
// failure there leaves the hand-off flags alone (the asset keeps the
// preview and the pool playhead keeps following it).
#[test]
fn a_failed_handoff_in_the_pool_keeps_the_flags() {
    let fake = FakeMpv::new();
    let mut app = App::new(asset_project(), temp_project_path("t"));
    open_pool_mode(&mut app, 0);
    app.set_message("media");
    let (tx, rx) = std::sync::mpsc::channel();
    app.preview = Some(PreviewJob::for_test(rx));
    tx.send(PreviewMsg::Done(Err("worker boom".into())))
        .unwrap();
    poll_preview(&mut app, &fake);
    assert!(app.pool_on_monitor, "the pool owns the monitor");
    assert_eq!(app.message, "media", "the pool drops build failures");
}

// `t`/`T` change the insert target while the pool is open, without
// disturbing the asset preview on the monitor.
#[test]
fn pool_t_switches_the_insert_track() {
    let mut p = asset_project();
    p.timeline.add_track(TrackKind::Audio); // track 1
    let mut app = App::new(p, temp_project_path("t"));
    app.loaded = true;
    open_pool_mode(&mut app, 0);
    let fake = FakeMpv::new();

    handle_key(&mut app, &fake, key('t'));
    assert_eq!(app.active(), 1, "t cycles to the next track");
    assert!(app.message.contains("a1"), "{}", app.message);
    assert!(
        fake.calls().is_empty(),
        "the asset preview is untouched: {:?}",
        fake.calls()
    );

    handle_key(&mut app, &fake, key('T'));
    assert_eq!(app.active(), 0, "T cycles back");

    // `<2>t` jumps to track 2 (1-based).
    handle_key(&mut app, &fake, key('2'));
    handle_key(&mut app, &fake, key('t'));
    assert_eq!(app.active(), 1);
    assert!(is_pool(&app), "still in the pool");
}

// `Ctrl-t` toggles the filmstrip rows in the pool. It must not fall through
// to the bare `t` arm, which would cycle the insert track instead.
#[test]
fn pool_ctrl_t_toggles_filmstrips_without_switching_tracks() {
    let mut p = asset_project();
    p.timeline.add_track(TrackKind::Audio); // track 1, so a flip would show
    let mut app = App::new(p, temp_project_path("pool-ctrl-t"));
    app.preview_enabled = true;
    app.loaded = true;
    app.active_track = 1; // a buggy bare-`t` match would cycle to 0
    open_pool_mode(&mut app, 0);
    let fake = FakeMpv::new();
    let ctrl_t = || KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL);

    handle_key(&mut app, &fake, ctrl_t());
    assert!(app.filmstrip_enabled, "Ctrl-t turns the strips on");
    assert_eq!(app.active(), 1, "and leaves the insert track alone");
    assert_eq!(app.message, "filmstrips on");
    assert!(
        fake.calls().is_empty(),
        "no monitor work: {:?}",
        fake.calls()
    );

    handle_key(&mut app, &fake, ctrl_t());
    assert!(!app.filmstrip_enabled, "Ctrl-t toggles them back off");
    assert_eq!(app.active(), 1);
    assert_eq!(app.message, "filmstrips off");

    // Bare `t`/`T` still own the track: they only cycle it.
    handle_key(&mut app, &fake, key('t'));
    assert_eq!(app.active(), 0, "t cycles to the next track");
    assert!(app.message.contains("v1"), "{}", app.message);
    handle_key(&mut app, &fake, key('T'));
    assert_eq!(app.active(), 1, "T cycles back");
    assert!(is_pool(&app), "still in the pool");
}

// The preview-off refusal is the same in the pool as in Normal mode: the key
// says why and the flag stays off, without disturbing the panel.
#[test]
fn pool_ctrl_t_refuses_filmstrips_without_a_preview() {
    let mut p = asset_project();
    p.timeline.add_track(TrackKind::Audio); // a bare-`t` fall-through would show
    let mut app = App::new(p, temp_project_path("pool-ctrl-t-off"));
    app.active_track = 1; // start on the audio track, not the default 0
    open_pool_mode(&mut app, 0);
    let fake = FakeMpv::new();

    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL),
    );
    assert!(!app.filmstrip_enabled, "no preview → no strips");
    assert!(app.message.contains("live preview"), "{}", app.message);
    assert_eq!(app.active(), 1, "and the track is untouched");
    assert!(is_pool(&app));
}

// Ctrl-t is a complete key, not a vim prefix: it clears an armed `gg` and
// consumes a count like every other non-`g` key.
#[test]
fn pool_ctrl_t_clears_pending_gg_and_consumes_the_count() {
    let mut app = App::new(asset_project(), temp_project_path("pool-ctrl-t-guards"));
    app.preview_enabled = true;
    app.loaded = true;
    open_pool_mode(&mut app, 0);
    let fake = FakeMpv::new();
    let ctrl_t = || KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL);

    handle_key(&mut app, &fake, key('g'));
    assert_eq!(app.pending, Pending::G, "a lone g arms the seek sequence");
    handle_key(&mut app, &fake, ctrl_t());
    assert_eq!(app.pending, Pending::None, "Ctrl-t cancels the pending gg");
    assert!(app.filmstrip_enabled, "and still toggles the strips");

    handle_key(&mut app, &fake, key('3'));
    assert_eq!(app.count, Some(3), "a count is building");
    handle_key(&mut app, &fake, ctrl_t());
    assert!(app.count.is_none(), "Ctrl-t consumes the count");
    assert!(!app.filmstrip_enabled, "and toggles the strips off");
    assert_eq!(app.active(), 0, "the count never selects a track");
}

// Reopening the pool returns to the row last selected.
#[test]
fn pool_reopen_returns_to_the_last_row() {
    let mut p = asset_project();
    p.add_asset("/media/blue.mp4".into(), p.asset(1).unwrap().probe.clone())
        .expect("asset");
    // Drop the gap so close_pool's composite EDL needs no black file (ffmpeg).
    p.timeline.video_track_mut().unwrap().segments.remove(1);
    let mut app = App::new(p, temp_project_path("t"));
    app.loaded = true;
    let fake = FakeMpv::new();

    handle_key(&mut app, &fake, key('m')); // open
    handle_key(&mut app, &fake, key('j')); // second row
    assert_eq!(pool_sel(&app), Some(1));
    set_pool_pos(&mut app, 3.0);

    handle_key(&mut app, &fake, key('m')); // close (captures row/clock)
    assert!(!is_pool(&app));
    handle_key(&mut app, &fake, key('m')); // reopen
    assert_eq!(pool_sel(&app), Some(1), "reopened on the last row");
    assert_eq!(pool_pos(&app), 3.0, "and at the last preview clock");
}

// The `:` command detour closes the panel to use the command line; the
// selected asset and clock survive that detour too.
#[test]
fn pool_command_preserves_the_pool_state() {
    let mut p = asset_project();
    p.add_asset("/media/blue.mp4".into(), p.asset(1).unwrap().probe.clone())
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments.remove(1); // no black file
    let mut app = App::new(p, temp_project_path("t"));
    app.loaded = true;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('m'));
    handle_key(&mut app, &fake, key('j'));
    set_pool_pos(&mut app, 4.0);
    handle_key(&mut app, &fake, key(':'));
    assert!(matches!(app.mode, Mode::Command(_)));
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
    );
    assert!(!is_pool(&app));

    handle_key(&mut app, &fake, key('m'));
    assert_eq!(pool_sel(&app), Some(1), "same asset selected");
    assert_eq!(pool_pos(&app), 4.0, "same preview clock");
}

// `a` in the pool asks the event loop for the import picker; the mode stays
// Pool so the loop can suspend and restore the terminal around yazi.
#[test]
fn pool_a_requests_the_import_picker() {
    let mut app = App::new(asset_project(), temp_project_path("t"));
    app.loaded = true;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('m')); // open the pool
    handle_key(&mut app, &fake, key('a'));
    assert!(app.pending_import_picker);
    assert!(is_pool(&app), "the pool stays open for the picker");
}

// Inserting on the base video track is a timeline insert: an audio track
// gets a gap of the same length, so its clip follows the picture.
#[test]
fn inserting_at_the_start_ripples_an_audio_track() {
    let mut p = asset_project();
    let (audio_asset, _) = p
        .add_asset(
            "/media/tone.m4a".into(),
            RawProbe {
                streams: vec![RawStream {
                    index: 0,
                    codec_type: Some("audio".into()),
                    codec_name: Some("aac".into()),
                    sample_rate: Some("48000".into()),
                    channels: Some(2),
                    ..Default::default()
                }],
                format: RawFormat {
                    format_name: "m4a".into(),
                    duration: Some("10".into()),
                    ..Default::default()
                },
            },
        )
        .expect("asset");
    let audio = p.timeline.add_track(TrackKind::Audio);
    p.timeline.track_mut(audio).unwrap().segments = vec![TimelineSegment::Clip(nle_core::Clip {
        id: 99,
        asset: audio_asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(2),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    })];
    let (spare, _) = p
        .add_asset("/media/spare.mp4".into(), p.asset(1).unwrap().probe.clone())
        .expect("asset");
    let mut app = App::new(p, temp_project_path("insert-ripple"));
    app.loaded = true;
    app.active_track = 0;
    app.playhead = 0.0;
    let sel = app
        .project
        .media
        .iter()
        .position(|a| a.id == spare)
        .unwrap();
    open_pool_mode(&mut app, sel);
    let fake = FakeMpv::new();
    insert_from_pool(&mut app, &fake);

    let audio_track = app.project.timeline.track(audio).unwrap();
    assert!(
        matches!(audio_track.segments.first(), Some(TimelineSegment::Gap(g)) if g.duration == Seconds::from_integer(10)),
        "the audio track takes the inserted 10 s: {:?}",
        audio_track.segments
    );
    assert_eq!(
        audio_track.start_of(1),
        Seconds::from_integer(10),
        "the audio clip moved with the insert"
    );
    assert_eq!(app.project.depth(), 1, "one undo entry");
}

#[test]
fn pool_source_marks_trim_the_insert() {
    let mut app = App::new(asset_project(), temp_project_path("pool-marks"));
    app.loaded = true;
    app.playhead = 0.0;
    open_pool_mode(&mut app, 0);
    let fake = FakeMpv::new();

    set_pool_pos(&mut app, 2.0);
    handle_key(&mut app, &fake, key('i'));
    set_pool_pos(&mut app, 4.0);
    handle_key(&mut app, &fake, key('o'));
    assert_eq!(
        app.source_marks(),
        PoolMarks {
            in_at: Some(2.0),
            out_at: Some(4.0)
        }
    );
    assert_eq!(
        super::super::view_state::load(app.project.path())
            .pool_marks
            .get(&1),
        Some(&PoolMarks {
            in_at: Some(2.0),
            out_at: Some(4.0)
        }),
        "marks persist in the session sidecar"
    );

    insert_from_pool(&mut app, &fake);
    let segs = &app.project.timeline.video_track().unwrap().segments;
    assert!(matches!(
        &segs[0],
        TimelineSegment::Clip(c)
            if c.asset == 1
                && c.asset_in == Seconds::from_integer(2)
                && c.asset_out == Seconds::from_integer(4)
    ));
    assert_eq!(segs[0].duration(), Seconds::from_integer(2));
}

#[test]
fn pool_source_marks_reject_an_out_before_in_and_clear() {
    let mut app = App::new(asset_project(), temp_project_path("pool-marks-reject"));
    app.loaded = true;
    open_pool_mode(&mut app, 0);
    let fake = FakeMpv::new();

    set_pool_pos(&mut app, 4.0);
    handle_key(&mut app, &fake, key('i'));
    set_pool_pos(&mut app, 2.0);
    handle_key(&mut app, &fake, key('o'));
    assert!(app.message.contains("after the in"), "{}", app.message);
    assert_eq!(app.source_marks().out_at, None);

    handle_key(&mut app, &fake, key('x'));
    assert_eq!(app.source_marks(), PoolMarks::default());
}

#[test]
fn pool_source_marks_are_per_asset() {
    let mut p = asset_project();
    let (other, _) = p
        .add_asset("/media/other.mp4".into(), p.asset(1).unwrap().probe.clone())
        .expect("asset");
    let mut app = App::new(p, temp_project_path("pool-marks-assets"));
    app.loaded = true;
    open_pool_mode(&mut app, 0);
    let fake = FakeMpv::new();
    set_pool_pos(&mut app, 1.0);
    handle_key(&mut app, &fake, key('i'));
    assert_eq!(app.source_marks().in_at, Some(1.0));

    open_pool_mode(&mut app, 1);
    assert_eq!(app.source_marks(), PoolMarks::default());
    set_pool_pos(&mut app, 2.0);
    handle_key(&mut app, &fake, key('o'));
    assert_eq!(app.source_marks().out_at, Some(2.0));
    assert_ne!(app.source_marks().in_at, Some(1.0));
    assert!(app.project.asset(other).is_some());
}

#[test]
fn pool_jumps_to_source_marks() {
    let mut app = App::new(asset_project(), temp_project_path("pool-mark-jump"));
    app.loaded = true;
    open_pool_mode(&mut app, 0);
    let fake = FakeMpv::new();

    set_pool_pos(&mut app, 2.0);
    handle_key(&mut app, &fake, key('i'));
    set_pool_pos(&mut app, 4.0);
    handle_key(&mut app, &fake, key('o'));

    set_pool_pos(&mut app, 0.0);
    handle_key(&mut app, &fake, key('I'));
    assert_eq!(pool_pos(&app), 2.0);
    assert_eq!(fake.calls(), vec![Call::SeekAbs(2.0)]);

    handle_key(&mut app, &fake, key('O'));
    assert_eq!(pool_pos(&app), 4.0);
    assert_eq!(fake.calls().last(), Some(&Call::SeekAbs(4.0)));

    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, key('I'));
    assert_eq!(app.message, "no in mark");
    handle_key(&mut app, &fake, key('O'));
    assert_eq!(app.message, "no out mark");
}

// A new asset takes the id one past the highest (`next_asset_id`). Removing
// an asset must drop its id-keyed caches, or a later import of a different
// file draws the removed one's waveform and walks its keyframes.
#[test]
fn removing_an_asset_prunes_its_cached_waveform() {
    use super::super::actions::run_action;
    use nle_core::action::Action;
    let mut app = App::new(asset_project(), temp_project_path("cache-prune"));
    app.loaded = true;
    let probe = app.project.media[0].probe.clone();
    let (id, _) = app
        .project
        .document_mut()
        .expect("direct test session")
        .add_asset("/media/spare.mp4".into(), probe, 0)
        .expect("asset");
    app.waveforms.insert(
        id,
        crate::waveform::Waveform {
            peaks: vec![0.5],
            duration: 1.0,
        },
    );
    app.keyframes.insert(id, vec![1.0]);
    app.thumbnails
        .insert(id, crate::thumbnails::Thumbnail { rgb: vec![0; 4] });
    app.pool_marks.insert(id, PoolMarks::default());
    let fake = FakeMpv::new();
    assert!(run_action(&mut app, &fake, &Action::AssetRm { id }));
    assert!(app.project.asset(id).is_none(), "the spare left the pool");
    assert!(
        app.waveforms.is_empty(),
        "stale waveform: {:?}",
        app.waveforms
    );
    assert!(app.keyframes.is_empty(), "stale keyframes");
    assert!(app.thumbnails.is_empty(), "stale thumbnail");
    assert!(app.pool_marks.is_empty(), "stale source marks");
}
