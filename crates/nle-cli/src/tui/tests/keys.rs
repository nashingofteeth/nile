use super::super::croc::CrocAct;
use super::super::keys::fx::form_for_effect;
use super::super::keys::{active_track_sync_action, completes_gg, handle_key};
use super::*;
use nle_core::Action;
use nle_core::Armed;
use nle_core::Seconds;
use nle_core::timeline::Effect;

// Ctrl-C quits from whichever panel owns the keys — raw mode means no
// SIGINT, and the panels added after normal mode each dropped the guard.
#[test]
fn ctrl_c_quits_from_every_panel() {
    use ratatui::crossterm::event::{KeyCode, KeyModifiers};
    let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    let modes: Vec<(&str, App)> = vec![
        ("normal", App::new(asset_project(), temp_project_path("t"))),
        ("command", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            a.mode = Mode::Command("import ".into());
            a
        }),
        ("extend", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            a.mode = Mode::Extend(ExtendState {
                track: 0,
                armed: Armed::Clip { id: 1, head: false },
                edge_pos: 3.0,
                ripple: false,
                lo: 0.0,
                hi: Some(9.0),
                mat: None,
                preview_off: Seconds::from_integer(-1),
                preview_speed: Seconds::from_integer(1),
            });
            a
        }),
        ("pool", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            open_pool_mode(&mut a, 0);
            a
        }),
        ("transition", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            a.mode = Mode::Transition(TransitionForm {
                id: 1,
                start: 2.0,
                kind: TransitionKind::Dissolve,
                current_kind: TransitionKind::Dissolve,
                color: "white".into(),
                frames: String::new(),
                rate: String::new(),
                current: 30,
                focus: TransitionFocus::Frames,
            });
            a
        }),
        ("fx list", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            a.mode = Mode::Fx(FxState {
                clip: 1,
                sel: 0,
                form: None,
            });
            a
        }),
        ("fx form", {
            let mut a = App::new(asset_project(), temp_project_path("t"));
            let effect = Effect::Crop {
                x: 0.0,
                y: 0.0,
                w: 100.0 - 0.0 - 0.0,
                h: 100.0 - 0.0 - 0.0,
                keys: Vec::new(),
                origin: Seconds::from_integer(0),
            };
            a.mode = Mode::Fx(FxState {
                clip: 1,
                sel: 0,
                form: Some(form_for_effect(&effect, 0)),
            });
            a
        }),
    ];
    for (name, mut app) in modes {
        let fake = FakeMpv::new();
        handle_key(&mut app, &fake, ctrl_c);
        assert!(app.quit, "[{name}] ctrl-c must quit");
    }
}

// A pasted count must not overflow the multiplier (debug panic) or step the
// playhead once per frame (a hang). It saturates and the move is one clamp.
#[test]
fn a_huge_count_saturates_and_lands_on_the_last_frame() {
    let mut app = App::new(asset_project(), temp_project_path("huge-count"));
    app.loaded = true;
    let fake = FakeMpv::new();
    for c in "999999999999999999999999".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    assert_eq!(app.count, Some(u32::MAX));
    handle_key(&mut app, &fake, key('f'));
    assert_eq!(app.count, None);
    assert_eq!(
        app.playhead,
        app.last_frame(),
        "huge count seeks to the end"
    );
}

// The same digit rule is shared by the pool and extend modes.
#[test]
fn a_huge_count_in_the_pool_does_not_panic() {
    let mut app = App::new(asset_project(), temp_project_path("huge-count-pool"));
    app.loaded = true;
    open_pool_mode(&mut app, 0);
    let fake = FakeMpv::new();
    for c in "999999999999999999999999".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    handle_key(&mut app, &fake, key('l'));
    assert_eq!(app.count, None);
}

// A count must not be a track key: `3` alone leaves the active track, then
// `3t` jumps (1-based) and `3l` seeks three seconds. This is the AGENTS
// hazard "bare 1..9 would break 3l".
#[test]
fn normal_mode_counts_jump_tracks_and_seek() {
    let mut project = asset_project();
    project.timeline.add_track(TrackKind::Video);
    project.timeline.add_track(TrackKind::Video);
    let mut app = App::new(project, temp_project_path("count-tracks"));
    app.loaded = true;
    let fake = FakeMpv::new();
    app.playhead = 1.0;

    handle_key(&mut app, &fake, key('3'));
    assert_eq!(app.count, Some(3), "the digit arms a count");
    assert_eq!(app.active_track, 0, "a bare digit must not switch tracks");

    handle_key(&mut app, &fake, key('t'));
    assert_eq!(app.count, None, "the count is consumed");
    assert_eq!(app.active_track, 2, "3t is track 3 (1-based)");

    app.playhead = 1.0;
    handle_key(&mut app, &fake, key('3'));
    assert_eq!(app.active_track, 2, "a digit alone never switches tracks");
    handle_key(&mut app, &fake, key('l'));
    assert_eq!(app.playhead, 4.0, "3l seeks three seconds");
}

// `a` is a thin mapping onto the catalog `Action::TrackSync`: the model owns
// the flag flip, notice, undo entry and master refusal.
#[test]
fn a_toggles_the_active_tracks_sync_flag() {
    let path = temp_project_path("sync-key");
    let mut project = asset_project();
    let overlay = project.timeline.add_track(TrackKind::Video);
    let audio = project.timeline.add_track(TrackKind::Audio);
    assert_eq!((overlay, audio), (1, 2), "two non-base tracks to address");
    project.save(&path).unwrap();
    let mut app = App::new(project, path.clone());
    app.loaded = true;
    app.playhead = 1.0;
    let fake = FakeMpv::new();
    let base_depth = app.project.depth();

    // The key builds the action for whichever track is active, inverting
    // that track's current flag.
    app.active_track = overlay;
    assert_eq!(
        active_track_sync_action(&app),
        Some(Action::TrackSync {
            track: overlay,
            sync: false
        }),
        "the key addresses the active track and inverts its flag"
    );

    // Non-base video: off then on, one history entry each, playhead put.
    handle_key(&mut app, &fake, key('a'));
    assert!(!app.project.timeline.track(overlay).unwrap().sync);
    assert!(app.message.contains("sync off"), "{}", app.message);
    assert_eq!(app.playhead, 1.0, "a sync toggle leaves the playhead put");
    assert_eq!(app.project.depth(), base_depth + 1, "one undo entry");

    handle_key(&mut app, &fake, key('a'));
    assert!(app.project.timeline.track(overlay).unwrap().sync);
    assert!(app.message.contains("synced"), "{}", app.message);
    assert_eq!(
        app.playhead, 1.0,
        "the second toggle keeps the playhead put"
    );
    assert_eq!(
        app.project.depth(),
        base_depth + 2,
        "each key press is one undo entry"
    );

    // Undo walks both presses back, one entry at a time.
    handle_key(&mut app, &fake, key('u'));
    assert!(
        !app.project.timeline.track(overlay).unwrap().sync,
        "the first undo restores sync off"
    );
    assert_eq!(app.project.depth(), base_depth + 1);
    handle_key(&mut app, &fake, key('u'));
    assert!(
        app.project.timeline.track(overlay).unwrap().sync,
        "the undo round-trip restores sync on"
    );
    assert_eq!(app.project.depth(), base_depth);
    assert_eq!(
        app.playhead, 1.0,
        "undoing a sync toggle keeps the playhead"
    );

    // Audio track: the same key follows the active track's index.
    app.active_track = audio;
    assert_eq!(
        active_track_sync_action(&app),
        Some(Action::TrackSync {
            track: audio,
            sync: false
        })
    );
    handle_key(&mut app, &fake, key('a'));
    assert!(!app.project.timeline.track(audio).unwrap().sync);
    assert_eq!(app.project.depth(), base_depth + 1);
    assert_eq!(app.playhead, 1.0);

    // Base video track: the existing master refusal notice, no change, no
    // history entry, playhead unchanged.
    app.active_track = 0;
    let before = app.project.depth();
    assert_eq!(
        active_track_sync_action(&app),
        Some(Action::TrackSync {
            track: 0,
            sync: false
        })
    );
    handle_key(&mut app, &fake, key('a'));
    assert!(
        app.project.timeline.track(0).unwrap().sync,
        "the master stays synced"
    );
    assert!(app.message.contains("master"), "{}", app.message);
    assert_eq!(
        app.project.depth(),
        before,
        "the refusal records no history entry"
    );
    assert_eq!(app.playhead, 1.0, "the refusal leaves the playhead put");

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
}

#[test]
fn play_and_pause_return_to_ambient_art() {
    let mut app = App::new(asset_project(), temp_project_path("transport-croc"));
    app.loaded = true;
    let fake = FakeMpv::new();

    app.paused = true;
    handle_key(&mut app, &fake, key(' '));
    assert_eq!(app.croc.act(), CrocAct::Idle, "play returns to ambient art");

    app.paused = false;
    handle_key(&mut app, &fake, key(' '));
    assert_eq!(app.croc.act(), CrocAct::Idle, "pause must not blink");
}

// The pool's `gg` needs both keys: a lone `g` only arms the sequence.
#[test]
fn completes_gg_needs_both_keys() {
    assert!(completes_gg(Pending::G, KeyCode::Char('g')));
    assert!(!completes_gg(Pending::None, KeyCode::Char('g')));
    assert!(!completes_gg(Pending::G, KeyCode::Char('G')));
}

#[test]
fn c_splits_and_s_opens_the_sequence_switcher() {
    let mut app = App::new(asset_project(), temp_project_path("split-key"));
    app.loaded = true;
    app.playhead = 1.0;
    let before = app.project.timeline.video_track().unwrap().segments.len();
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('c'));
    assert_eq!(
        app.project.timeline.video_track().unwrap().segments.len(),
        before + 1,
        "c should split the clip"
    );
    assert!(matches!(app.mode, Mode::Normal));

    let before = app.project.timeline.video_track().unwrap().segments.len();
    handle_key(&mut app, &fake, key('s'));
    assert!(
        matches!(app.mode, Mode::Sequences(_)),
        "s opens the switcher, got {:?}",
        app.mode
    );
    assert_eq!(
        app.project.timeline.video_track().unwrap().segments.len(),
        before,
        "s must not split"
    );
}

#[test]
fn speed_key_opens_the_rate_prompt() {
    let mut app = App::new(asset_project(), temp_project_path("speed-key"));
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('r'));
    assert!(matches!(app.mode, Mode::Command(ref s) if s == "speed "));
}

// The pair was flipped: `r` speeds, `R` reloads.
#[test]
fn reload_is_uppercase_r() {
    let mut app = App::new(asset_project(), temp_project_path("reload-key"));
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('R'));
    assert!(app.reload_requested, "R asks the loop for a reload");
    assert!(matches!(app.mode, Mode::Normal), "{:?}", app.mode);
    handle_key(&mut app, &fake, key('r'));
    assert!(matches!(app.mode, Mode::Command(ref s) if s == "speed "));
}

#[test]
fn e_and_upper_e_enter_extend_with_the_ripple_default_and_toggle() {
    let fake = FakeMpv::new();
    let mut app = App::new(watchable_project(), temp_project_path("extend-e"));
    app.loaded = true;
    app.playhead = 3.0; // boundary between clip #1 and the gap
    handle_key(&mut app, &fake, key('e'));
    assert!(
        matches!(&app.mode, Mode::Extend(st) if !st.ripple),
        "e enters extend without ripple: {}",
        app.message
    );

    let mut upper = App::new(watchable_project(), temp_project_path("extend-E"));
    upper.loaded = true;
    upper.playhead = 3.0;
    handle_key(&mut upper, &fake, key('E'));
    assert!(
        matches!(&upper.mode, Mode::Extend(st) if st.ripple),
        "E enters extend with ripple: {}",
        upper.message
    );
    handle_key(&mut upper, &fake, key('E'));
    assert!(
        matches!(&upper.mode, Mode::Extend(st) if !st.ripple),
        "E toggles ripple off"
    );
    assert!(upper.message.contains("preserve"), "{}", upper.message);
    handle_key(&mut upper, &fake, key('E'));
    assert!(
        matches!(&upper.mode, Mode::Extend(st) if st.ripple),
        "E toggles ripple on"
    );
    assert!(upper.message.contains("ripple ON"), "{}", upper.message);
}

#[test]
fn a_refused_colon_command_writes_one_notice() {
    let mut app = App::new(asset_project(), temp_project_path("cmd-refusal-one"));
    app.loaded = true;
    let fake = FakeMpv::new();
    app.notice_writes = 0;
    handle_key(&mut app, &fake, key(':'));
    for c in "split --at".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    assert!(!app.message.is_empty(), "the refusal has a message");
    assert_eq!(
        app.notice_writes, 1,
        "the refusal writes one notice, not two: {}",
        app.message
    );
}

// `}` / `{` are `:marker next` / `:marker prev` through the real normal-mode
// handler. One shared step means the same strict rule, the same persisted
// cursor, and the same single notice.
#[test]
fn marker_keys_step_between_chapters() {
    let path = temp_project_path("marker-keys");
    asset_project().save(&path).unwrap();
    let mut app = App::new(asset_project(), path.clone());
    app.loaded = true;
    let fake = FakeMpv::new();
    // Two chapters on the active sequence: 1 s and 5 s.
    app.playhead = 1.0;
    cmd(&mut app, "marker Intro");
    app.playhead = 5.0;
    cmd(&mut app, "marker Outro");

    // `}` is the next chapter, and it writes the cursor the command writes.
    app.playhead = 0.0;
    app.notice_writes = 0;
    let depth = app.project.depth();
    handle_key(&mut app, &fake, key(']'));
    assert_eq!(app.playhead, 1.0);
    assert_eq!(
        app.project.depth(),
        depth,
        "a marker step writes no history entry"
    );
    assert_eq!(
        secs(&Project::load(&path).unwrap().playhead),
        1.0,
        "the key persists the same cursor `:marker next` does"
    );
    assert_eq!(
        app.notice_writes, 1,
        "one message write, not two: {}",
        app.message
    );

    handle_key(&mut app, &fake, key(']'));
    assert_eq!(
        app.playhead, 5.0,
        "the second press reaches the second chapter"
    );
    handle_key(&mut app, &fake, key('['));
    assert_eq!(app.playhead, 1.0, "prev steps back");

    // Strict, like the command: a miss leaves the playhead (and the monitor)
    // alone.
    let calls = fake.calls().len();
    handle_key(&mut app, &fake, key('['));
    assert_eq!(app.playhead, 1.0, "a miss leaves the playhead put");
    assert_eq!(
        fake.calls().len(),
        calls,
        "a miss does not seek the monitor"
    );
    assert!(
        app.message.contains("no previous marker"),
        "{}",
        app.message
    );
    assert_eq!(
        secs(&Project::load(&path).unwrap().playhead),
        1.0,
        "a marker miss leaves the file untouched"
    );

    // The `:` route is unchanged: same landing, same notice shape.
    app.playhead = 0.0;
    assert!(cmd(&mut app, "marker next").contains("marker →"));
    assert_eq!(app.playhead, 1.0);
    app.playhead = 5.0;
    assert!(cmd(&mut app, "marker prev").contains("marker →"));
    assert_eq!(app.playhead, 1.0, ":marker prev lands like the prev key");

    // A forward miss is strict too: no move, no monitor call.
    app.playhead = 5.0;
    let calls = fake.calls().len();
    handle_key(&mut app, &fake, key(']'));
    assert_eq!(app.playhead, 5.0, "a miss leaves the playhead put");
    assert_eq!(
        fake.calls().len(),
        calls,
        "a forward miss does not seek the monitor"
    );
    assert!(app.message.contains("no next marker"), "{}", app.message);
    assert_eq!(
        secs(&Project::load(&path).unwrap().playhead),
        1.0,
        "a forward marker miss leaves the file untouched"
    );

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
}

#[test]
fn ctrl_keys_cancel_a_pending_sequence() {
    use ratatui::crossterm::event::{KeyCode, KeyModifiers};
    let mut app = App::new(asset_project(), temp_project_path("ctrl-pending"));
    let fake = FakeMpv::new();
    let ctrl = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
    for (starter, chord) in [('d', 'b'), ('g', 'f'), ('d', 't')] {
        handle_key(&mut app, &fake, key(starter));
        assert_ne!(app.pending, Pending::None, "starter {starter:?}");
        handle_key(&mut app, &fake, ctrl(chord));
        assert_eq!(
            app.pending,
            Pending::None,
            "Ctrl-{chord} must cancel the pending sequence"
        );
    }
}

#[test]
fn extend_ctrl_keys_cancel_a_pending_sequence() {
    use ratatui::crossterm::event::{KeyCode, KeyModifiers};
    let mut app = App::new(asset_project(), temp_project_path("extend-ctrl-pending"));
    app.mode = Mode::Extend(ExtendState {
        track: 0,
        armed: Armed::Clip { id: 1, head: false },
        edge_pos: 3.0,
        ripple: false,
        lo: 0.0,
        hi: Some(9.0),
        mat: None,
        preview_off: Seconds::from_integer(-1),
        preview_speed: Seconds::from_integer(1),
    });
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('g'));
    assert_eq!(app.pending, Pending::G);
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL),
    );
    assert_eq!(app.pending, Pending::None);
}

// A key seek is still a write: a shell that moved the cursor first wins.
#[test]
fn marker_key_refuses_a_foreign_write() {
    let path = temp_project_path("marker-key-foreign");
    asset_project().save(&path).unwrap();
    let mut app = App::new(asset_project(), path.clone());
    app.loaded = true;
    let fake = FakeMpv::new();
    app.playhead = 1.0;
    cmd(&mut app, "marker Intro");

    // A shell moved the stored cursor after we started.
    let mut shell = Project::load(&path).unwrap();
    shell.set_playhead(2.0);
    shell.save(&path).unwrap();

    app.playhead = 0.0;
    handle_key(&mut app, &fake, key(']'));
    assert_eq!(app.playhead, 1.0, "the seek still lands in memory");
    assert!(app.reload_pending, "the caller adopts the foreign file");
    assert!(
        app.message.contains("not saved: t.json changed on disk"),
        "{}",
        app.message
    );
    assert_eq!(
        secs(&Project::load(&path).unwrap().playhead),
        2.0,
        "the foreign cursor was not clobbered"
    );

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
}

/// Inside a rendered window the cached EDL plays; Play must not start a
/// stream (the stream slices mid-clip and lands a frame off the model).
#[test]
fn play_unpauses_the_edl_inside_a_ready_window() {
    let fake = FakeMpv::new();
    let mut app = App::new(watchable_project(), temp_project_path("ready-play"));
    app.stream_enabled = true;
    app.preview_needs_proxy = true;
    app.last_preview = Some(crate::preview::PreviewBuild::from("edl://ready"));
    app.preview_ready = vec![(0.0, 5.0)];
    app.playhead = 2.0;
    app.paused = true;
    app.loaded = true;
    handle_key(&mut app, &fake, key(' '));
    assert!(app.stream.is_none(), "the ready EDL plays, no stream");
    assert!(
        fake.calls().iter().any(|c| matches!(c, Call::TogglePause)),
        "{:?}",
        fake.calls()
    );
}

#[test]
fn shift_c_cuts_every_track_at_the_playhead() {
    use ratatui::crossterm::event::{KeyCode, KeyModifiers};
    let mut p = asset_project();
    let ti = p.timeline.add_track(TrackKind::Video);
    let mut clip = match p.timeline.tracks[0].segments[0].clone() {
        TimelineSegment::Clip(c) => c,
        _ => panic!("asset_project starts with a clip"),
    };
    clip.id = 99;
    p.timeline.tracks[ti].segments = vec![TimelineSegment::Clip(clip)];
    let mut app = App::new(p, temp_project_path("shift-c-all"));
    app.loaded = true;
    app.playhead = 1.0;
    let fake = FakeMpv::new();
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Char('C'), KeyModifiers::SHIFT),
    );
    assert_eq!(app.project.timeline.tracks[0].segments.len(), 4);
    assert_eq!(app.project.timeline.tracks[ti].segments.len(), 2);
    assert!(app.message.contains("split 2 clips at"), "{}", app.message);
    assert_eq!(app.playhead, 1.0, "a cut leaves the playhead on the cut");
    assert_eq!(app.croc.act(), CrocAct::Snap, "{}", app.message);
    let depth = app.project.depth();
    handle_key(&mut app, &fake, key('u'));
    assert_eq!(app.project.depth(), depth - 1, "one undo entry");
    assert_eq!(app.project.timeline.tracks[0].segments.len(), 3);
    assert_eq!(app.project.timeline.tracks[ti].segments.len(), 1);
}
