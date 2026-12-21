use super::super::keys::handle_key;
use super::*;
use nle_core::time::Seconds;

// `x` adds a cross-dissolve at the boundary under the playhead.
#[test]
fn x_key_adds_a_transition() {
    let mut app = App::new(asset_project(), temp_project_path("x-key"));
    app.loaded = true;
    app.playhead = 3.0; // asset_project's clip|gap cut
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('X'));
    let track = app.project.timeline.video_track().unwrap();
    assert!(
        track
            .segments
            .iter()
            .any(|s| matches!(s, TimelineSegment::Transition(_))),
        "a transition was added: {:?}",
        track.segments
    );
}

// Inside a blend `x` opens the transition menu, not the clip's
// effects panel; entering frames retimes in one batch.
#[test]
fn x_on_a_transition_opens_the_length_form() {
    let mut app = App::new(asset_project(), temp_project_path("trans-form"));
    app.loaded = true;
    app.playhead = 3.0;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('X')); // a 12-frame dissolve at the clip|gap cut
    assert_eq!(app.playhead, 2.8, "inside the new blend");

    handle_key(&mut app, &fake, key('x'));
    let Mode::Transition(form) = &app.mode else {
        panic!("expected the transition form, got {:?}", app.mode)
    };
    assert_eq!((form.current, form.start), (12, 2.6));
    assert!(matches!(form.kind, TransitionKind::Dissolve));

    for c in "15".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    assert!(matches!(app.mode, Mode::Normal), "{:?}", app.mode);
    let track = app.project.timeline.video_track().unwrap();
    let blend = track
        .segments
        .iter()
        .find_map(|s| match s {
            TimelineSegment::Transition(t) => Some(t),
            _ => None,
        })
        .unwrap();
    assert_eq!(blend.dur, Seconds::new(1, 2));
    assert!(app.message.contains("retime transition"), "{}", app.message);
}

#[test]
fn opening_transition_form_does_not_put_key_hints_in_the_message() {
    let mut app = App::new(asset_project(), temp_project_path("trans-hints"));
    app.loaded = true;
    app.playhead = 3.0;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('X')); // add the dissolve to open on
    handle_key(&mut app, &fake, key('x'));
    let Mode::Transition(form) = &app.mode else {
        panic!("expected the transition form, got {:?}", app.mode)
    };
    assert_eq!(
        app.message,
        format!("transition #{}", form.id),
        "the notice names the target, not the form's keys"
    );
    let hints = super::super::panels::hints_for(&app).join("\n");
    assert!(
        hints.contains("digits/hex edit") && hints.contains("enter"),
        "hints_for still renders the form keys: {hints}"
    );
}

// `X` on a blend opens the same form; a count pre-fills the frames.
#[test]
fn x_and_a_count_edit_the_transition_frames() {
    let mut app = App::new(asset_project(), temp_project_path("trans-x"));
    app.loaded = true;
    app.playhead = 3.0;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('X'));

    handle_key(&mut app, &fake, key('1'));
    handle_key(&mut app, &fake, key('5'));
    handle_key(&mut app, &fake, key('X'));
    let Mode::Transition(form) = &app.mode else {
        panic!("expected the transition form, got {:?}", app.mode)
    };
    assert_eq!(form.frames, "15", "the count pre-fills the field");
    assert_eq!(form.current, 12);
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );

    // Without a count the input starts blank and shows the current value.
    handle_key(&mut app, &fake, key('X'));
    let Mode::Transition(form) = &app.mode else {
        panic!("expected the transition form, got {:?}", app.mode)
    };
    assert!(form.frames.is_empty());
    assert_eq!(form.current, 15);
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
    );
}

// A blank form keeps the length; a refusal keeps the form open.
#[test]
fn a_transition_form_keeps_the_length_on_blank_or_refusal() {
    let mut app = App::new(asset_project(), temp_project_path("trans-blank"));
    app.loaded = true;
    app.playhead = 3.0;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('X'));
    handle_key(&mut app, &fake, key('x'));

    // A blank commit is a no-op: it must not reanchor the blend under the
    // playhead (the form may close without touching the model). The default
    // 12-frame blend spans [2.6, 3.0).
    app.playhead = 2.8;
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    assert!(matches!(app.mode, Mode::Normal));
    assert!(app.message.contains("unchanged"), "{}", app.message);
    assert_eq!(
        app.playhead, 2.8,
        "an unchanged retime must not move the playhead"
    );

    // A count larger than the clip's handle is refused in place.
    handle_key(&mut app, &fake, key('X'));
    for c in "10000".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    assert!(
        matches!(app.mode, Mode::Transition(_)),
        "the form stays open: {:?}",
        app.mode
    );
    assert!(app.message.contains("no more tail"), "{}", app.message);
    assert_eq!(
        app.playhead, 2.8,
        "a refused retime must not move the playhead"
    );
}

// `r` on a blend opens the menu focused on the rate row; 50% doubles it.
#[test]
fn r_on_a_transition_opens_the_menu_focused_on_rate() {
    let mut app = App::new(asset_project(), temp_project_path("trans-r"));
    app.loaded = true;
    app.playhead = 3.0;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('X'));

    handle_key(&mut app, &fake, key('r'));
    let Mode::Transition(form) = &app.mode else {
        panic!("expected transition form, got {:?}", app.mode);
    };
    assert_eq!(form.focus, TransitionFocus::Rate);
    assert!(form.rate.is_empty());
    for c in "50".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    assert!(matches!(app.mode, Mode::Normal), "{:?}", app.mode);
    let track = app.project.timeline.video_track().unwrap();
    let blend = track
        .segments
        .iter()
        .find_map(|s| match s {
            TimelineSegment::Transition(t) => Some(t),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        blend.dur,
        Seconds::new(4, 5),
        "50% doubles the 12-frame default"
    );
    assert!(app.message.contains("retime transition"), "{}", app.message);
}

// `X` lands in the middle of the new blend — the cut the transition was
// added to — not on either edge.
#[test]
fn x_lands_on_the_transition_midpoint() {
    let mut app = App::new(asset_project(), temp_project_path("x-cut"));
    app.loaded = true;
    app.playhead = 3.0; // asset_project's clip|gap cut
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('X'));
    assert_eq!(app.playhead, 2.8, "the middle of the 12-frame blend");
    let track = app.project.timeline.video_track().unwrap();
    let blend = track
        .segments
        .iter()
        .position(|s| matches!(s, TimelineSegment::Transition(_)))
        .expect("a transition was added");
    assert_eq!(
        track.start_of(blend) + track.segments[blend].duration(),
        Seconds::from_integer(3),
        "the blend ends on the cut"
    );
}

// `xx` adds the transition and leaves the effects panel; a refused add
// keeps it open so it can be retried.
#[test]
fn xx_adds_a_transition_and_exits_effects_mode() {
    let mut app = App::new(asset_project(), temp_project_path("xx-exit"));
    app.loaded = true;
    app.playhead = 3.0; // clip|gap cut
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('x'));
    assert!(is_fx(&app), "the first x opens the panel");
    handle_key(&mut app, &fake, key('x'));
    assert!(
        matches!(app.mode, Mode::Normal),
        "the second x exits the panel: {:?}",
        app.mode
    );
    assert!(app.message.starts_with("transition"), "{}", app.message);
    assert!(
        app.project
            .timeline
            .video_track()
            .unwrap()
            .segments
            .iter()
            .any(|s| matches!(s, TimelineSegment::Transition(_))),
        "the transition landed"
    );
    assert_eq!(app.playhead, 2.8, "the new blend's midpoint");

    // Not on a cut: the add fails, so the panel stays open.
    let mut app = App::new(asset_project(), temp_project_path("xx-fail"));
    app.loaded = true;
    app.playhead = 1.0;
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, key('x'));
    assert!(is_fx(&app), "a refused transition keeps the panel open");
}

fn transition_of(app: &App) -> nle_core::timeline::Transition {
    app.project
        .timeline
        .video_track()
        .unwrap()
        .segments
        .iter()
        .find_map(|s| match s {
            TimelineSegment::Transition(t) => Some(t.clone()),
            _ => None,
        })
        .expect("a transition")
}

fn up() -> KeyEvent {
    KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)
}
fn down() -> KeyEvent {
    KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)
}
fn tab() -> KeyEvent {
    KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)
}
fn enter() -> KeyEvent {
    KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)
}
fn esc() -> KeyEvent {
    KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)
}
fn left() -> KeyEvent {
    KeyEvent::new(KeyCode::Left, KeyModifiers::NONE)
}
fn right() -> KeyEvent {
    KeyEvent::new(KeyCode::Right, KeyModifiers::NONE)
}

#[test]
fn transition_menu_focus_moves_with_tab_and_arrows() {
    let mut app = App::new(asset_project(), temp_project_path("trans-focus"));
    app.loaded = true;
    app.playhead = 3.0;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('X'));
    handle_key(&mut app, &fake, key('x'));
    let focus = |app: &App| match &app.mode {
        Mode::Transition(f) => f.focus,
        other => panic!("expected form, got {other:?}"),
    };
    assert_eq!(focus(&app), TransitionFocus::Frames);
    handle_key(&mut app, &fake, tab());
    assert_eq!(focus(&app), TransitionFocus::Rate);
    handle_key(&mut app, &fake, tab());
    assert_eq!(focus(&app), TransitionFocus::Rate, "tab clamps at the end");
    handle_key(&mut app, &fake, up());
    assert_eq!(focus(&app), TransitionFocus::Frames);
    handle_key(&mut app, &fake, up());
    assert_eq!(focus(&app), TransitionFocus::Color);
    handle_key(&mut app, &fake, up());
    assert_eq!(focus(&app), TransitionFocus::Type);
    handle_key(&mut app, &fake, up());
    assert_eq!(focus(&app), TransitionFocus::Type, "up clamps at the top");
    handle_key(&mut app, &fake, down());
    assert_eq!(focus(&app), TransitionFocus::Color);
}

#[test]
fn transition_menu_cycles_kind_keeps_duration_and_undoes() {
    let mut app = App::new(asset_project(), temp_project_path("trans-kind"));
    app.loaded = true;
    app.playhead = 3.0;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('X'));
    let before = transition_of(&app);
    let depth = app.project.depth();
    app.playhead = 2.7; // inside the blend, away from its midpoint

    handle_key(&mut app, &fake, key('x'));
    // `t` cycles dissolve -> fade -> dip (white default) from any row.
    handle_key(&mut app, &fake, key('t'));
    let Mode::Transition(form) = &app.mode else {
        panic!("expected form, got {:?}", app.mode);
    };
    assert_eq!(form.kind, TransitionKind::FadeBlack);
    handle_key(&mut app, &fake, right());
    let Mode::Transition(form) = &app.mode else {
        panic!("expected form, got {:?}", app.mode);
    };
    assert!(
        matches!(form.kind, TransitionKind::Dip { color } if color == nle_core::timeline::Rgb::WHITE)
    );
    assert_eq!(form.color, "white", "switching to dip defaults to white");
    handle_key(&mut app, &fake, left());
    handle_key(&mut app, &fake, left());
    assert!(matches!(
        &app.mode,
        Mode::Transition(f) if f.kind == TransitionKind::Dissolve
    ));
    handle_key(&mut app, &fake, right());
    assert!(matches!(
        &app.mode,
        Mode::Transition(f) if f.kind == TransitionKind::FadeBlack
    ));
    handle_key(&mut app, &fake, enter());
    assert!(matches!(app.mode, Mode::Normal), "{:?}", app.mode);
    let after = transition_of(&app);
    assert_eq!(after.kind, TransitionKind::FadeBlack);
    assert_eq!(after.dur, before.dur, "kind-only keeps the current length");
    assert_eq!(after.id, before.id);
    assert_eq!(after.a, before.a);
    assert_eq!(after.b, before.b);
    assert_eq!(app.playhead, 2.7, "kind-only keeps the playhead frame");
    assert_eq!(app.project.depth(), depth + 1);
    assert!(app.message.contains("change transition"), "{}", app.message);

    handle_key(&mut app, &fake, key('u'));
    assert_eq!(transition_of(&app), before, "undo restores the dissolve");
}

#[test]
fn transition_menu_edits_and_prefills_dip_color() {
    let mut app = App::new(asset_project(), temp_project_path("trans-dip-color"));
    app.loaded = true;
    app.playhead = 3.0;
    let fake = FakeMpv::new();
    let _ = cmd(
        &mut app,
        "transition dip --at 3 --color '#12abff' --frames 12",
    );
    let before = transition_of(&app);
    assert_eq!(
        before.kind,
        TransitionKind::Dip {
            color: nle_core::timeline::Rgb {
                r: 0x12,
                g: 0xab,
                b: 0xff
            }
        }
    );
    app.playhead = 2.8;
    handle_key(&mut app, &fake, key('x'));
    let Mode::Transition(form) = &app.mode else {
        panic!("expected form, got {:?}", app.mode);
    };
    assert_eq!(form.color, "#12abff", "the current dip color is pre-filled");
    assert_eq!(form.focus, TransitionFocus::Frames);
    handle_key(&mut app, &fake, up());
    assert_eq!(
        match &app.mode {
            Mode::Transition(f) => f.focus,
            _ => unreachable!(),
        },
        TransitionFocus::Color
    );
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
    );
    for c in "#ff00ff".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    handle_key(&mut app, &fake, enter());
    assert!(matches!(app.mode, Mode::Normal), "{:?}", app.mode);
    let after = transition_of(&app);
    assert_eq!(
        after.kind,
        TransitionKind::Dip {
            color: nle_core::timeline::Rgb {
                r: 0xff,
                g: 0x00,
                b: 0xff
            }
        }
    );
    assert_eq!(after.dur, before.dur, "color-only keeps the duration");
    assert_eq!(after.id, before.id);
    assert_eq!(after.a, before.a);
    assert_eq!(after.b, before.b);
}

#[test]
fn transition_menu_invalid_color_keeps_form_open_and_changes_nothing() {
    let mut app = App::new(asset_project(), temp_project_path("trans-bad-color"));
    app.loaded = true;
    app.playhead = 3.0;
    let fake = FakeMpv::new();
    let _ = cmd(&mut app, "transition dip --at 3 --color '#12abff'");
    let before = transition_of(&app);
    let depth = app.project.depth();
    app.playhead = 2.8;
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, up()); // color row
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
    );
    for c in "red".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    handle_key(&mut app, &fake, enter());
    assert!(matches!(app.mode, Mode::Transition(_)), "{:?}", app.mode);
    assert!(
        app.message
            .contains("dip color expects white, black, or #rrggbb"),
        "{}",
        app.message
    );
    assert_eq!(transition_of(&app), before);
    assert_eq!(app.project.depth(), depth);
    assert_eq!(app.playhead, 2.8, "a refused edit leaves the playhead");
    handle_key(&mut app, &fake, esc());
    assert!(matches!(app.mode, Mode::Normal));
}

#[test]
fn transition_menu_refuses_frames_and_rate_together() {
    let mut app = App::new(asset_project(), temp_project_path("trans-conflict"));
    app.loaded = true;
    app.playhead = 3.0;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('X'));
    let before = transition_of(&app);
    let depth = app.project.depth();
    app.playhead = 2.8;
    handle_key(&mut app, &fake, key('x'));
    for c in "15".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    handle_key(&mut app, &fake, tab());
    for c in "50".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    handle_key(&mut app, &fake, enter());
    assert!(matches!(app.mode, Mode::Transition(_)), "{:?}", app.mode);
    assert!(app.message.contains("frames or rate"), "{}", app.message);
    assert_eq!(transition_of(&app), before);
    assert_eq!(app.project.depth(), depth);
    assert_eq!(app.playhead, 2.8, "a refused conflict leaves the playhead");

    // Clearing the rate lets the staged frames commit.
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
    );
    handle_key(&mut app, &fake, enter());
    assert!(matches!(app.mode, Mode::Normal), "{:?}", app.mode);
    assert_eq!(transition_of(&app).dur, Seconds::new(1, 2));
}

#[test]
fn transition_menu_kind_and_rate_apply_in_one_undo_step() {
    let mut app = App::new(asset_project(), temp_project_path("trans-kind-rate"));
    app.loaded = true;
    app.playhead = 3.0;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('X'));
    let before = transition_of(&app);
    let depth = app.project.depth();
    app.playhead = 2.8;
    handle_key(&mut app, &fake, key('r'));
    for c in "50".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    handle_key(&mut app, &fake, key('t')); // dissolve -> fade black
    handle_key(&mut app, &fake, enter());
    assert!(matches!(app.mode, Mode::Normal), "{:?}", app.mode);
    let after = transition_of(&app);
    assert_eq!(after.kind, TransitionKind::FadeBlack);
    assert_eq!(after.dur, Seconds::new(4, 5));
    assert_eq!(app.project.depth(), depth + 1, "one undo entry");
    handle_key(&mut app, &fake, key('u'));
    assert_eq!(transition_of(&app), before, "undo restores kind and length");
}

#[test]
fn transition_menu_esc_cancels_staged_changes() {
    let mut app = App::new(asset_project(), temp_project_path("trans-esc"));
    app.loaded = true;
    app.playhead = 3.0;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('X'));
    let before = transition_of(&app);
    let depth = app.project.depth();
    app.playhead = 2.8;
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, key('t'));
    handle_key(&mut app, &fake, esc());
    assert!(matches!(app.mode, Mode::Normal));
    assert_eq!(transition_of(&app), before);
    assert_eq!(app.project.depth(), depth);
    assert_eq!(app.playhead, 2.8);
}

#[test]
fn transition_menu_t_cycles_kind_from_dip_color_row() {
    let mut app = App::new(asset_project(), temp_project_path("trans-dip-color-t"));
    app.loaded = true;
    app.playhead = 3.0;
    let fake = FakeMpv::new();
    let _ = cmd(
        &mut app,
        "transition dip --at 3 --color '#12abff' --frames 12",
    );
    app.playhead = 2.8;
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, up());
    assert_eq!(
        match &app.mode {
            Mode::Transition(f) => f.focus,
            _ => unreachable!(),
        },
        TransitionFocus::Color
    );
    handle_key(&mut app, &fake, key('t'));
    let Mode::Transition(form) = &app.mode else {
        panic!("expected form, got {:?}", app.mode);
    };
    assert_eq!(form.kind, TransitionKind::Dissolve, "t cycles from Color");
    assert_eq!(
        form.color, "#12abff",
        "the prefilled color is not corrupted"
    );

    // Default white color: t still cycles instead of appending.
    let mut app = App::new(asset_project(), temp_project_path("trans-dip-white-t"));
    app.loaded = true;
    app.playhead = 3.0;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('X'));
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, key('t')); // dissolve -> fade
    handle_key(&mut app, &fake, key('t')); // fade -> dip (white)
    handle_key(&mut app, &fake, up()); // color row
    assert!(matches!(
        &app.mode,
        Mode::Transition(f) if f.kind == TransitionKind::Dip {
            color: nle_core::timeline::Rgb::WHITE
        } && f.color == "white"
    ));
    handle_key(&mut app, &fake, key('t'));
    assert!(matches!(
        &app.mode,
        Mode::Transition(f) if f.kind == TransitionKind::Dissolve && f.color == "white"
    ));
}

#[test]
fn transition_menu_types_named_dip_color() {
    let mut app = App::new(asset_project(), temp_project_path("trans-named-color"));
    app.loaded = true;
    app.playhead = 3.0;
    let fake = FakeMpv::new();
    let _ = cmd(
        &mut app,
        "transition dip --at 3 --color '#12abff' --frames 12",
    );
    let before = transition_of(&app);
    app.playhead = 2.8;
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, up());
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
    );
    for c in "white".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    let Mode::Transition(form) = &app.mode else {
        panic!("expected form, got {:?}", app.mode);
    };
    assert_eq!(form.color, "white", "t completes the named color");
    handle_key(&mut app, &fake, enter());
    assert!(matches!(app.mode, Mode::Normal), "{:?}", app.mode);
    let after = transition_of(&app);
    assert_eq!(
        after.kind,
        TransitionKind::Dip {
            color: nle_core::timeline::Rgb::WHITE
        }
    );
    assert_eq!(after.dur, before.dur);
    assert_eq!(after.id, before.id);

    // Reopen and type the other named color.
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, up());
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
    );
    for c in "black".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    handle_key(&mut app, &fake, enter());
    let after = transition_of(&app);
    assert_eq!(
        after.kind,
        TransitionKind::Dip {
            color: nle_core::timeline::Rgb::BLACK
        }
    );
    assert_eq!(after.dur, before.dur);
}
