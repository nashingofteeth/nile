use super::*;

// A yank writes the register the CLI reads (`nile paste`), so a shell
// and the TUI can hand segments back and forth.
#[test]
fn a_yank_writes_the_shared_register_file() {
    let path = temp_project_path("register");
    let mut app = App::new(asset_project(), path.clone());
    app.playhead = 1.0;
    cmd(&mut app, "yank");
    assert!(matches!(
        app.project
            .register()
            .as_ref()
            .and_then(|r| r.entries.first())
            .map(|e| &e.segment),
        Some(TimelineSegment::Clip(_))
    ));
    assert!(
        nle_store::register_path(&path).exists(),
        "the register sidecar is written on yank"
    );
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

#[test]
fn speed_command_retimes_and_ripples() {
    let mut app = App::new(asset_project(), temp_project_path("speed-cmd"));
    app.loaded = true;
    app.playhead = 0.5; // inside clip #1 [0..3)
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('r')); // -> :speed
    for c in "50".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    // clip #1 at 50%: its 3s of source now occupy 6s of timeline, so the
    // gap and clip #2 slide right (a speed change always ripples).
    let track = app.project.timeline.video_track().unwrap();
    let TimelineSegment::Clip(c) = &track.segments[0] else {
        panic!("expected clip")
    };
    assert_eq!(c.speed, Seconds::new(1, 2));
    assert_eq!(track.segments[0].duration(), Seconds::from_integer(6));
    assert_eq!(track.start_of(1), Seconds::from_integer(6));
}

#[test]
fn purge_command_snaps_a_drifted_clip() {
    // Give clip #1 a fractional (drifted) duration before it becomes a
    // Document: 60.4 frames at 30fps.
    let mut p = asset_project();
    if let TimelineSegment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        c.asset_out = c.asset_in + Seconds::new(604, 300);
    }
    let mut app = App::new(p, temp_project_path("purge"));
    let msg = cmd(&mut app, "purge");
    assert!(msg.contains("purged"), "{msg}");
    let TimelineSegment::Clip(c) = &app.project.timeline.video_track().unwrap().segments[0] else {
        panic!("expected clip")
    };
    assert_eq!(
        c.asset_out - c.asset_in,
        Seconds::from_integer(2),
        "snapped to 60 frames"
    );
}

// `:transition fade` picks the fade-through-black kind.
#[test]
fn transition_command_adds_a_fade() {
    let mut app = App::new(asset_project(), temp_project_path("trans-cmd"));
    app.loaded = true;
    app.playhead = 3.0;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key(':'));
    for c in "transition fade".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    let track = app.project.timeline.video_track().unwrap();
    assert!(
        track.segments.iter().any(
            |s| matches!(s, TimelineSegment::Transition(t) if t.kind == TransitionKind::FadeBlack)
        ),
        "a fade was added: {:?}",
        track.segments
    );
}

// `:add --track 0` is refused like every other command (tracks are 1-based);
// it used to silently mean track 1.
#[test]
fn colon_add_refuses_track_zero() {
    let mut app = App::new(asset_project(), temp_project_path("add-track0"));
    app.loaded = true;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key(':'));
    for c in "add red.mp4 --track 0".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    assert!(app.message.contains("1-based"), "{}", app.message);
}

// `:effect crop` appends an effect to a clip.
#[test]
fn effect_command_adds_an_effect() {
    let mut app = App::new(asset_project(), temp_project_path("effect-cmd"));
    app.loaded = true;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key(':'));
    for c in "effect crop --clip 1 --x 10 --w 90".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    let track = app.project.timeline.video_track().unwrap();
    let TimelineSegment::Clip(c) = &track.segments[0] else {
        panic!("expected a clip")
    };
    assert_eq!(
        c.effects,
        vec![nle_core::timeline::Effect::Crop {
            x: 10.0,
            y: 0.0,
            w: 100.0 - 10.0 - 0.0,
            h: 100.0 - 0.0 - 0.0,
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        }]
    );
}

// `:text add` and `:text set` are the TUI entry for rendered titles (no new
// key): they drive the same catalog actions as `nile text`, defaulting --at
// and --clip to the playhead/segment under it.
#[test]
fn text_command_adds_and_sets_a_title() {
    let path = temp_project_path("text-cmd");
    let mut app = App::new(asset_project(), path);
    app.loaded = true;
    app.playhead = 1.0;
    let msg = cmd(&mut app, "text add Hello --dur 1");
    assert!(!msg.is_empty(), "a notice names the edit");
    let track = app.project.timeline.video_track().unwrap();
    let text = track
        .segments
        .iter()
        .find_map(|s| match s {
            TimelineSegment::Text(t) => Some(t.clone()),
            _ => None,
        })
        .expect("the text segment was added");
    assert_eq!(text.text, "Hello");
    assert_eq!(text.duration, Seconds::from_integer(1));
    assert_eq!(text.style, nle_core::timeline::TextStyle::default());

    // Set addresses the text under the playhead (or --clip N).
    app.playhead = 1.5;
    let msg = cmd(&mut app, "text set New --color #ff0000 --size-pct 20");
    assert!(!msg.is_empty());
    let track = app.project.timeline.video_track().unwrap();
    let edited = track
        .segments
        .iter()
        .find_map(|s| match s {
            TimelineSegment::Text(t) => Some(t.clone()),
            _ => None,
        })
        .expect("the text is still there");
    assert_eq!(edited.id, text.id);
    assert_eq!(edited.text, "New");
    assert_eq!(edited.style.size_pct, 20);
}
