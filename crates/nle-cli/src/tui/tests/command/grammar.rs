use super::*;

// The `:cmd` grammar answers to the same flags as the CLI, with --at
// defaulting to the playhead. `action::parse` is the one grammar; the CLI
// routes its argv here after clap, so the parity tests compare spellings
// rather than two hand-written mappings.
#[test]
fn the_colon_defaults_use_the_active_track() {
    let mut p = asset_project();
    let ti = p.timeline.add_track(TrackKind::Video);
    let mut app = App::new(p, temp_project_path("cmd-active"));
    app.active_track = ti;
    app.playhead = 1.0;
    assert_eq!(
        action::parse("split", &parse_defaults(&app)).unwrap(),
        Action::Split { track: ti, at: 1.0 },
        "an omitted --track uses the active track, not 0"
    );
}

#[test]
fn the_command_line_runs_catalog_actions() {
    let mut app = App::new(asset_project(), temp_project_path("cmd-grammar"));
    app.playhead = 1.0;
    let d = parse_defaults(&app);
    assert_eq!(
        action::parse("delete --at 2 --ripple", &d).unwrap(),
        Action::Delete {
            track: 0,
            target: Target::At(2.0),
            ripple: true,
        }
    );
    assert_eq!(
        action::parse("split", &d).unwrap(),
        Action::Split { track: 0, at: 1.0 }
    );
    assert_eq!(
        action::parse("split-all", &d).unwrap(),
        Action::SplitAll { at: 1.0 }
    );
    assert_eq!(
        action::parse("speed 50", &d).unwrap(),
        Action::SetSpeed {
            track: 0,
            clip: 1,
            rate: Seconds::new(1, 2),
        }
    );
    // Unknown verbs fall through to the front-end's own commands.
    assert!(
        run_command(&mut app, &FakeMpv::new(), "nope")
            .unwrap()
            .contains("unknown")
    );
}

// `:help` names the available commands.
#[test]
fn help_command_lists_commands() {
    let mut app = App::new(asset_project(), temp_project_path("help"));
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key(':'));
    for c in "help".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    assert!(app.message.contains(":import"), "{}", app.message);
    assert!(app.message.contains(":track"), "{}", app.message);
}

// A command line opened from the pool (`:`) puts the timeline back on the
// monitor when it closes, or the monitor keeps playing the pooled file
// while the UI shows the timeline.
#[test]
fn a_command_from_the_pool_restores_the_timeline() {
    let fake = FakeMpv::new();
    let mut app = App::new(asset_project(), temp_project_path("pool-cmd"));
    app.loaded = true;
    handle_key(&mut app, &fake, key('M')); // open the pool
    handle_key(&mut app, &fake, key(':')); // …and the command line
    assert!(matches!(app.mode, Mode::Command(_)));
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
    );
    assert!(matches!(app.mode, Mode::Normal));
    assert!(
        app.reload_requested,
        "the timeline goes back on the monitor"
    );

    // The no-yazi fallback opens the pre-filled import line and remembers
    // that it came from the pool.
    let mut app = App::new(asset_project(), temp_project_path("pool-cmd2"));
    app.loaded = true;
    handle_key(&mut app, &fake, key('M'));
    handle_key(&mut app, &fake, key('a'));
    assert!(app.pending_import_picker);
    open_import_fallback(&mut app);
    assert_eq!(app.mode, Mode::Command("import ".to_string()));
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
    );
    assert!(app.reload_requested);

    // A `:` line opened from Normal does not force a reload.
    let mut app = App::new(asset_project(), temp_project_path("pool-cmd3"));
    app.loaded = true;
    handle_key(&mut app, &fake, key(':'));
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
    );
    assert!(!app.reload_requested);
}
