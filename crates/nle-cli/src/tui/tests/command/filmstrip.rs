use super::*;

#[test]
fn filmstrip_command_refuses_without_a_preview() {
    let mut app = App::new(asset_project(), temp_project_path("filmstrip-cmd"));
    assert!(!app.filmstrip_enabled);
    let notice = cmd(&mut app, "filmstrip");
    assert!(notice.contains("preview"), "{notice}");
    assert!(!app.filmstrip_enabled, "the refusal leaves the flag off");
    assert_eq!(cmd(&mut app, "filmstrip off"), "filmstrips off");
    assert!(!app.filmstrip_enabled);
    assert!(cmd(&mut app, "filmstrip maybe").contains("on|off"));
}

#[test]
fn filmstrip_command_toggles_with_a_preview() {
    let mut app = App::new(asset_project(), temp_project_path("filmstrip-cmd-live"));
    app.preview_enabled = true;
    assert_eq!(cmd(&mut app, "filmstrip on"), "filmstrips on");
    assert!(app.filmstrip_enabled);
    assert!(app.filmstrip_job.is_some(), "a worker was spawned");
    assert_eq!(cmd(&mut app, "filmstrip off"), "filmstrips off");
    assert!(!app.filmstrip_enabled);
}

#[test]
fn ctrl_t_filmstrip_refuses_without_a_preview_and_toggles_with_one() {
    let mut app = App::new(asset_project(), temp_project_path("filmstrip-key"));
    let fake = FakeMpv::new();
    assert!(!app.filmstrip_enabled);
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL),
    );
    assert!(!app.filmstrip_enabled, "the refusal leaves the flag off");
    assert!(app.message.contains("preview"), "{}", app.message);

    app.preview_enabled = true;
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL),
    );
    assert!(app.filmstrip_enabled);
    assert_eq!(app.message, "filmstrips on");
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL),
    );
    assert!(!app.filmstrip_enabled);
    assert_eq!(app.message, "filmstrips off");
}

// `:filmstrip` is a view toggle, not a timeline edit: typed from the pool it
// keeps the panel (and the monitor on the asset) instead of handing back the
// timeline, so the next tick cannot replace its notice with "timeline
// reloaded".
#[test]
fn filmstrip_command_from_the_pool_keeps_the_pool_open() {
    let mut app = App::new(asset_project(), temp_project_path("filmstrip-pool"));
    app.preview_enabled = true;
    app.loaded = true;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('m')); // open the pool
    set_pool_pos(&mut app, 2.0);
    handle_key(&mut app, &fake, key(':'));
    // The panel state is captured at `:`, not reconstructed from the reopen
    // memory. A close+reopen would land on 9.0 and reload the asset preview.
    app.last_pool_pos = 9.0;
    let calls_before = fake.calls().len();
    for c in "filmstrip on".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );

    assert!(is_pool(&app), "the pool stays open: {:?}", app.mode);
    assert!(app.filmstrip_enabled);
    assert_eq!(app.message, "filmstrips on");
    assert_eq!(
        pool_pos(&app),
        2.0,
        "the preview clock captured at ':' is restored, not the reopen memory"
    );
    assert_eq!(
        fake.calls().len(),
        calls_before,
        "no preview reload: {:?}",
        fake.calls()
    );
    assert!(
        !app.reload_requested,
        "a view toggle never requests the timeline hand-back"
    );

    // The tick's save/refresh path keeps the notice: it does not rebuild the
    // monitor or re-message the panel.
    assert!(persist_and_refresh(&mut app, &fake));
    assert_eq!(app.message, "filmstrips on");
    assert!(is_pool(&app));

    let run = |app: &mut App, line: &str| {
        handle_key(app, &fake, key(':'));
        for c in line.chars() {
            handle_key(app, &fake, key(c));
        }
        handle_key(
            app,
            &fake,
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
        );
    };
    run(&mut app, "filmstrip off");
    assert!(is_pool(&app));
    assert!(!app.filmstrip_enabled);
    assert_eq!(app.message, "filmstrips off");
    assert!(!app.reload_requested);
}

// A malformed filmstrip line is still a view toggle. The tokenizer's syntax
// error (`--on`) and the command's on|off error keep the pool open, so the
// next tick cannot replace either notice with "timeline reloaded".
#[test]
fn filmstrip_bad_flag_stays_in_the_pool() {
    let mut app = App::new(asset_project(), temp_project_path("filmstrip-pool-bad"));
    app.loaded = true;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('m')); // open the pool
    let run = |app: &mut App, line: &str| {
        handle_key(app, &fake, key(':'));
        for c in line.chars() {
            handle_key(app, &fake, key(c));
        }
        handle_key(
            app,
            &fake,
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
        );
    };

    // `split_args` fails before the dispatcher sees the verb; the first token
    // still names the view toggle.
    run(&mut app, "filmstrip --on");
    assert!(is_pool(&app), "a tokenizer error keeps the pool");
    assert!(app.message.contains("--on"), "{}", app.message);
    assert!(!app.filmstrip_enabled);
    assert!(!app.reload_requested);

    // A parsed but invalid argument takes the command's own refusal path.
    run(&mut app, "filmstrip foo");
    assert!(is_pool(&app));
    assert!(app.message.contains("on|off"), "{}", app.message);
    assert!(!app.filmstrip_enabled);
    assert!(!app.reload_requested);
}

// The honest preview-off refusal survives the pool detour: the panel stays
// open, the flag stays off, and the notice says why.
#[test]
fn filmstrip_command_from_the_pool_refuses_without_a_preview() {
    let mut app = App::new(asset_project(), temp_project_path("filmstrip-pool-off"));
    assert!(!app.preview_enabled);
    app.loaded = true;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('m')); // open the pool
    handle_key(&mut app, &fake, key(':'));
    for c in "filmstrip on".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );

    assert!(is_pool(&app), "the panel stays open");
    assert!(!app.filmstrip_enabled, "the refusal leaves the flag off");
    assert!(app.message.contains("live preview"), "{}", app.message);
    assert!(!app.reload_requested);
}

// From Normal mode `:filmstrip` still closes the command line and lands as a
// normal session toggle (the pool hand-off is not involved).
#[test]
fn filmstrip_command_from_normal_leaves_the_command_line() {
    let mut app = App::new(asset_project(), temp_project_path("filmstrip-normal"));
    app.preview_enabled = true;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key(':'));
    for c in "filmstrip on".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );

    assert!(matches!(app.mode, Mode::Normal));
    assert!(app.filmstrip_enabled);
    assert_eq!(app.message, "filmstrips on");
    assert!(!app.reload_requested);
}
