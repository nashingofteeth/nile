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

// Inside a blend `x` opens the transition length form, not the clip's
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
        hints.contains("digits edit") && hints.contains("enter"),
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

// `R` on a blend pre-fills the transition rate command; 50% doubles it.
#[test]
fn r_on_a_transition_prefills_the_rate_command() {
    let mut app = App::new(asset_project(), temp_project_path("trans-r"));
    app.loaded = true;
    app.playhead = 3.0;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('X'));

    handle_key(&mut app, &fake, key('r'));
    assert!(
        matches!(app.mode, Mode::Command(ref s) if s == "transition --percent "),
        "{:?}",
        app.mode
    );
    for c in "50".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    handle_key(
        &mut app,
        &fake,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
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
