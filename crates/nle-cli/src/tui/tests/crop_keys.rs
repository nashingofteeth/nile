//! The crop-keyframe list: see keys, navigate/jump, toggle ease, add at the
//! playhead, delete, and edit geometry/time through the crop-key form.

use nle_core::time::Seconds;
use nle_core::timeline::{CropKey, Ease, Effect};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

use super::super::keys::handle_key;
use super::super::panels::{crop_keys::render_effect_keys, hints_for};
use super::*;

fn make_key(at: i64, x: f64, y: f64, w: f64, h: f64, ease: Ease) -> CropKey {
    CropKey::of(Seconds::from_integer(at), x, y, w, h, ease)
}

fn keyed_app() -> (App, FakeMpv) {
    let mut p = asset_project();
    let TimelineSegment::Clip(clip) = &mut p.timeline.tracks[0].segments[0] else {
        panic!("fixture clip");
    };
    clip.effects.push(Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![
            make_key(0, 10.0, 10.0, 50.0, 80.0, Ease::Linear),
            make_key(1, 20.0, 20.0, 60.0, 60.0, Ease::Smoothstep),
        ],
        origin: Seconds::from_integer(0),
    });
    let mut app = App::new(p, temp_project_path("crop-keys"));
    app.loaded = true;
    app.playhead = 0.0;
    (app, FakeMpv::new())
}

fn crop_keys(app: &App) -> Vec<CropKey> {
    let clip = clip_by_id(&app.project, 1).expect("clip #1");
    match &clip.effects[0] {
        Effect::Crop { keys, .. } => keys.clone(),
        other => panic!("not a crop: {other:?}"),
    }
}

fn grid(app: &App, width: u16, height: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
    term.draw(|f| render_effect_keys(f, f.area(), app)).unwrap();
    let buf = term.backend().buffer();
    (0..height)
        .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

fn enter() -> KeyEvent {
    KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)
}

fn tab() -> KeyEvent {
    KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)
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

fn right_with(modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(KeyCode::Right, modifiers)
}

fn up() -> KeyEvent {
    KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)
}

fn down() -> KeyEvent {
    KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)
}

#[test]
fn enter_on_a_keyed_crop_lists_its_keys() {
    let (mut app, fake) = keyed_app();
    handle_key(&mut app, &fake, key('x'));
    assert!(matches!(app.mode, Mode::Fx(_)));
    handle_key(&mut app, &fake, enter());
    assert!(
        matches!(app.mode, Mode::EffectKeys(state) if state.clip == 1 && state.effect == 0),
        "{:?}",
        app.mode
    );
    assert!(
        status_row(&app).contains("EFFECT KEYS"),
        "{}",
        status_row(&app)
    );
    let text = grid(&app, 100, 8);
    for want in [
        "crop keys",
        "clip #1",
        "0 s",
        "1 s",
        "10.00",
        "60.00",
        "smoothstep",
    ] {
        assert!(text.contains(want), "missing {want:?}:\n{text}");
    }
    let hints = hints_for(&app).join(" ");
    assert!(hints.contains("enter edit"), "{hints}");
    assert!(hints.contains("e ease"), "{hints}");
    assert!(hints.contains("↑/↓ select"), "{hints}");
}

#[test]
fn arrows_select_and_jump_while_normal_motions_still_work() {
    let (mut app, fake) = keyed_app();
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    handle_key(&mut app, &fake, down());
    assert!((app.playhead - 1.0).abs() < 1e-9, "{}", app.playhead);
    // Normal `l` seeks without moving the key or leaving the panel.
    handle_key(&mut app, &fake, key('l'));
    assert!((app.playhead - 2.0).abs() < 1e-9, "{}", app.playhead);
    assert_eq!(crop_keys(&app)[1].at, Seconds::from_integer(1));
    assert!(matches!(app.mode, Mode::EffectKeys(_)));
    handle_key(&mut app, &fake, up());

    handle_key(&mut app, &fake, key('e'));
    assert_eq!(crop_keys(&app)[0].ease, Ease::Smoothstep);
    handle_key(&mut app, &fake, key('e'));
    assert_eq!(crop_keys(&app)[0].ease, Ease::Linear);
}

#[test]
fn a_adds_at_the_playhead_and_x_deletes_but_keeps_one() {
    let (mut app, fake) = keyed_app();
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    app.playhead = 2.0;
    handle_key(&mut app, &fake, key('a'));
    let after = crop_keys(&app);
    assert_eq!(after.len(), 3, "{after:?}");
    assert_eq!(after[2].at, Seconds::from_integer(2));
    assert!(
        matches!(&app.mode, Mode::EffectKeys(state) if state.sel == 2),
        "{:?}",
        app.mode
    );
    handle_key(&mut app, &fake, key('x'));
    assert_eq!(crop_keys(&app).len(), 2);
    assert_eq!(app.message, "crop key deleted");
    handle_key(&mut app, &fake, key('x'));
    assert_eq!(
        crop_keys(&app).len(),
        1,
        "deleting the second key leaves one"
    );
    handle_key(&mut app, &fake, key('x'));
    assert_eq!(crop_keys(&app).len(), 1, "the last key is kept");
    assert!(app.message.contains("at least one key"), "{}", app.message);
}

fn head_extended_app() -> (App, FakeMpv) {
    let mut p = asset_project();
    let TimelineSegment::Clip(clip) = &mut p.timeline.tracks[0].segments[0] else {
        panic!("fixture clip");
    };
    clip.effects.push(Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 50.0,
        h: 100.0,
        keys: vec![make_key(0, 10.0, 10.0, 50.0, 80.0, Ease::Linear)],
        origin: -Seconds::from_integer(1),
    });
    let mut app = App::new(p, temp_project_path("crop-keys-head"));
    app.loaded = true;
    app.playhead = 0.0;
    (app, FakeMpv::new())
}

fn far_key_head_extended_app() -> (App, FakeMpv) {
    let mut p = asset_project();
    let TimelineSegment::Clip(clip) = &mut p.timeline.tracks[0].segments[0] else {
        panic!("fixture clip");
    };
    clip.effects.push(Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 50.0,
        h: 100.0,
        keys: vec![make_key(i64::MAX, 10.0, 10.0, 50.0, 80.0, Ease::Linear)],
        origin: -Seconds::from_integer(1),
    });
    let mut app = App::new(p, temp_project_path("crop-keys-far"));
    app.loaded = true;
    app.playhead = 0.0;
    (app, FakeMpv::new())
}

#[test]
fn a_refuses_an_overflowing_head_hold_rebase_without_panicking() {
    let (mut app, fake) = far_key_head_extended_app();
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    handle_key(&mut app, &fake, key('a'));
    assert!(
        app.message.contains("out of range"),
        "typed refusal: {}",
        app.message
    );
    let clip = clip_by_id(&app.project, 1).expect("clip");
    let Effect::Crop { keys, origin, .. } = &clip.effects[0] else {
        panic!("crop");
    };
    assert_eq!(*origin, -Seconds::from_integer(1), "origin untouched");
    assert_eq!(keys.len(), 1, "no key added");
}

#[test]
fn a_adds_a_key_in_a_head_extended_hold_by_rebasing() {
    let (mut app, fake) = head_extended_app();
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    handle_key(&mut app, &fake, key('a'));
    assert_eq!(app.message, "crop key added");
    let clip = clip_by_id(&app.project, 1).expect("clip");
    let Effect::Crop { keys, origin, .. } = &clip.effects[0] else {
        panic!("crop");
    };
    assert_eq!(*origin, Seconds::from_integer(0), "the line rebased");
    assert_eq!(keys.len(), 2, "{keys:?}");
    assert_eq!(keys[0].at, Seconds::from_integer(0));
    assert_eq!(keys[1].at, Seconds::from_integer(1));
    assert!(matches!(&app.mode, Mode::EffectKeys(state) if state.sel == 0));
}

#[test]
fn m_moves_a_key_into_a_head_extended_hold_by_rebasing() {
    let (mut app, fake) = head_extended_app();
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    handle_key(&mut app, &fake, key('m'));
    assert_eq!(app.message, "crop key moved to 0 s");
    let clip = clip_by_id(&app.project, 1).expect("clip");
    let Effect::Crop { keys, origin, .. } = &clip.effects[0] else {
        panic!("crop");
    };
    assert_eq!(*origin, Seconds::from_integer(0), "the line rebased");
    assert_eq!(keys.len(), 1, "{keys:?}");
    assert_eq!(keys[0].at, Seconds::from_integer(0));
}

#[test]
fn the_key_form_rebases_when_the_time_lands_in_a_head_extended_hold() {
    let (mut app, fake) = head_extended_app();
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    handle_key(&mut app, &fake, enter());
    handle_key(&mut app, &fake, key('0'));
    handle_key(&mut app, &fake, key('.'));
    handle_key(&mut app, &fake, key('5'));
    handle_key(&mut app, &fake, enter());
    let clip = clip_by_id(&app.project, 1).expect("clip");
    let Effect::Crop { keys, origin, .. } = &clip.effects[0] else {
        panic!("crop");
    };
    assert_eq!(*origin, Seconds::from_integer(0), "the line rebased");
    assert_eq!(keys.len(), 1, "{keys:?}");
    assert_eq!(keys[0].at, Seconds::new(1, 2));
}

#[test]
fn enter_edits_geometry_and_time_and_esc_returns_to_the_list() {
    let (mut app, fake) = keyed_app();
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());

    handle_key(&mut app, &fake, enter());
    let Mode::Fx(st) = &app.mode else {
        panic!("form expected, got {:?}", app.mode);
    };
    let form = st.form.as_ref().expect("form");
    assert_eq!(form.kind, "crop key");
    assert!(form.keyframe.is_some());
    // Esc leaves the form back on the key list.
    handle_key(&mut app, &fake, esc());
    assert!(matches!(app.mode, Mode::EffectKeys(_)), "{:?}", app.mode);

    // Edit key 0's x: jump to the x field, type 30, apply.
    handle_key(&mut app, &fake, enter());
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, tab());
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, key('3'));
    handle_key(&mut app, &fake, key('0'));
    handle_key(&mut app, &fake, enter());
    assert!(matches!(app.mode, Mode::EffectKeys(_)), "{:?}", app.mode);
    assert_eq!(crop_keys(&app)[0].x, 30.0);

    // Move key 1 to 0.5 s.
    handle_key(&mut app, &fake, down());
    handle_key(&mut app, &fake, enter());
    handle_key(&mut app, &fake, key('0'));
    handle_key(&mut app, &fake, key('.'));
    handle_key(&mut app, &fake, key('5'));
    handle_key(&mut app, &fake, enter());
    let moved = crop_keys(&app);
    assert_eq!(moved.len(), 2);
    assert_eq!(moved[1].at, Seconds::new(1, 2));
}

#[test]
fn k_opens_the_list_on_a_static_crop_to_add_the_first_key() {
    let mut p = asset_project();
    let TimelineSegment::Clip(clip) = &mut p.timeline.tracks[0].segments[0] else {
        panic!("fixture clip");
    };
    clip.effects.push(Effect::Crop {
        x: 10.0,
        y: 10.0,
        w: 80.0,
        h: 80.0,
        keys: Vec::new(),
        origin: Seconds::from_integer(0),
    });
    let mut app = App::new(p, temp_project_path("crop-keys-static"));
    app.loaded = true;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, key('K'));
    assert!(matches!(app.mode, Mode::EffectKeys(_)), "{:?}", app.mode);
    assert!(grid(&app, 80, 8).contains("no keys yet"));
    handle_key(&mut app, &fake, key('a'));
    assert_eq!(crop_keys(&app).len(), 1);
}

#[test]
fn left_right_move_by_frame_and_honor_counts() {
    let (mut app, fake) = keyed_app();
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    handle_key(&mut app, &fake, right());
    assert_eq!(crop_keys(&app)[0].at, Seconds::new(1, 30));
    handle_key(&mut app, &fake, key('3'));
    handle_key(&mut app, &fake, right());
    assert_eq!(crop_keys(&app)[0].at, Seconds::new(4, 30));
    handle_key(&mut app, &fake, left());
    assert_eq!(crop_keys(&app)[0].at, Seconds::new(3, 30));
    assert!(app.message.contains("moved to"), "{}", app.message);
}

#[test]
fn moves_refuse_a_collision_or_leaving_the_clip() {
    let (mut app, fake) = keyed_app();
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    // Key 0 is at 0 s: Left leaves; Shift+Right crosses 1 s where key 1 sits.
    handle_key(&mut app, &fake, left());
    assert_eq!(crop_keys(&app)[0].at, Seconds::from_integer(0));
    assert!(app.message.contains("visible span"), "{}", app.message);
    handle_key(&mut app, &fake, right_with(KeyModifiers::SHIFT));
    assert_eq!(crop_keys(&app)[0].at, Seconds::from_integer(0));
    assert!(app.message.contains("another crop key"), "{}", app.message);
    // Key 1 at 1 s can move later by a second.
    handle_key(&mut app, &fake, down());
    handle_key(&mut app, &fake, right_with(KeyModifiers::SHIFT));
    assert_eq!(crop_keys(&app)[1].at, Seconds::from_integer(2));
}

#[test]
fn m_snaps_to_the_playhead_and_follows_the_reordered_key() {
    let (mut app, fake) = keyed_app();
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    app.playhead = 2.0;
    handle_key(&mut app, &fake, key('m'));
    let after = crop_keys(&app);
    assert_eq!(after[1].at, Seconds::from_integer(2));
    assert_eq!(after[0].at, Seconds::from_integer(1));
    assert!(
        matches!(&app.mode, Mode::EffectKeys(state) if state.sel == 1),
        "selection follows the moved key: {:?}",
        app.mode
    );
    assert!(app.message.contains("2 s"), "{}", app.message);
}

#[test]
fn intercepted_key_cancels_a_pending_sequence() {
    let (mut app, fake) = keyed_app();
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    let before = app.project.timeline.video_track().unwrap().segments.len();

    handle_key(&mut app, &fake, key('d'));
    assert_eq!(app.pending, Pending::D, "d arms the delete sequence");
    handle_key(&mut app, &fake, key('e'));
    assert_eq!(
        app.pending,
        Pending::None,
        "intercepted e cancels the pending d"
    );
    handle_key(&mut app, &fake, key('d'));
    assert_eq!(
        app.project.timeline.video_track().unwrap().segments.len(),
        before,
        "d,e,d must not complete dd and delete the clip"
    );
    assert!(
        matches!(&app.project.timeline.video_track().unwrap().segments[0], TimelineSegment::Clip(c) if c.id == 1),
        "clip #1 survives"
    );
}

#[test]
fn a_clip_starting_later_still_uses_clip_relative_key_time() {
    let mut p = asset_project();
    // Move clip #1 behind a 2 s gap: sequence time 2..5, local time 0..3.
    let TimelineSegment::Clip(mut clip) = p.timeline.tracks[0].segments.remove(0) else {
        panic!("fixture clip");
    };
    clip.effects.push(Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![
            make_key(0, 10.0, 10.0, 50.0, 80.0, Ease::Linear),
            make_key(1, 20.0, 20.0, 60.0, 60.0, Ease::Smoothstep),
        ],
        origin: Seconds::from_integer(0),
    });
    p.timeline.tracks[0].segments.insert(
        0,
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(2),
        }),
    );
    p.timeline.tracks[0]
        .segments
        .insert(1, TimelineSegment::Clip(clip));
    let mut app = App::new(p, temp_project_path("crop-keys-offset"));
    app.loaded = true;
    app.playhead = 2.0;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    let text = grid(&app, 100, 8);
    assert!(
        text.contains("0 s"),
        "local time 0, not sequence 2:\n{text}"
    );
    assert!(!text.contains(" 2 s"), "{text}");

    // Editing the first key to 0.5 s is within the segment (2..5) and works.
    handle_key(&mut app, &fake, enter());
    handle_key(&mut app, &fake, key('0'));
    handle_key(&mut app, &fake, key('.'));
    handle_key(&mut app, &fake, key('5'));
    handle_key(&mut app, &fake, enter());
    assert_eq!(crop_keys(&app)[0].at, Seconds::new(1, 2));
    assert!(matches!(app.mode, Mode::EffectKeys(_)), "{:?}", app.mode);
}

#[test]
fn enter_opens_a_keyed_eq_list_and_edits_its_key() {
    use nle_core::timeline::{EqKey, EqParams};
    let mut p = asset_project();
    let TimelineSegment::Clip(clip) = &mut p.timeline.tracks[0].segments[0] else {
        panic!("fixture clip");
    };
    clip.effects.push(Effect::Eq {
        brightness: 0.0,
        contrast: 1.0,
        saturation: 1.0,
        keys: vec![
            EqKey::new(
                Seconds::from_integer(0),
                Ease::Linear,
                EqParams {
                    brightness: 0.5,
                    contrast: 1.0,
                    saturation: 1.0,
                    temperature: 6500.0,
                    tint: 0.0,
                    highlights: 0.0,
                    shadows: 0.0,
                },
            ),
            EqKey::new(
                Seconds::from_integer(1),
                Ease::Smoothstep,
                EqParams {
                    brightness: -0.5,
                    contrast: 1.1,
                    saturation: 0.8,
                    temperature: 6500.0,
                    tint: 0.0,
                    highlights: 0.0,
                    shadows: 0.0,
                },
            ),
        ],
        origin: Seconds::from_integer(0),
        temperature: 6500.0,
        tint: 0.0,
        highlights: 0.0,
        shadows: 0.0,
    });
    let mut app = App::new(p, temp_project_path("eq-keys"));
    app.loaded = true;
    app.playhead = 0.0;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('x'));
    // Enter on a keyed effect opens its key list (not only crop).
    handle_key(&mut app, &fake, enter());
    assert!(
        matches!(app.mode, Mode::EffectKeys(state) if state.clip == 1 && state.effect == 0),
        "{:?}",
        app.mode
    );
    assert_eq!(app.message, "eq keys");
    assert!(
        status_row(&app).contains("EFFECT KEYS"),
        "{}",
        status_row(&app)
    );
    let text = grid(&app, 100, 8);
    for want in ["eq keys", "0 s", "1 s", "0.50", "-0.50", "smoothstep"] {
        assert!(text.contains(want), "missing {want:?}:\n{text}");
    }

    // Edit key 0's brightness through the generic eq-key form.
    handle_key(&mut app, &fake, enter());
    let Mode::Fx(st) = &app.mode else {
        panic!("form expected, got {:?}", app.mode);
    };
    let form = st.form.as_ref().expect("form");
    assert_eq!(form.kind, "eq key");
    assert!(form.keyframe.is_some());
    handle_key(&mut app, &fake, key('b'));
    for c in "0.25".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    handle_key(&mut app, &fake, enter());
    assert!(matches!(app.mode, Mode::EffectKeys(_)), "{:?}", app.mode);
    let clip = clip_by_id(&app.project, 1).expect("clip");
    let Effect::Eq { keys, .. } = &clip.effects[0] else {
        panic!("eq");
    };
    assert_eq!(keys[0].brightness, 0.25);
    assert_eq!(keys[1].brightness, -0.5, "the other key is untouched");

    // Toggle ease on the selected key.
    handle_key(&mut app, &fake, key('e'));
    let clip = clip_by_id(&app.project, 1).expect("clip");
    let Effect::Eq { keys, .. } = &clip.effects[0] else {
        panic!("eq");
    };
    assert_eq!(keys[0].ease, Ease::Smoothstep);
}

#[test]
fn eq_key_form_edits_all_colour_controls() {
    use nle_core::timeline::{EqKey, EqParams};
    let mut p = asset_project();
    let TimelineSegment::Clip(clip) = &mut p.timeline.tracks[0].segments[0] else {
        panic!("fixture clip");
    };
    clip.effects.push(Effect::Eq {
        brightness: 0.0,
        contrast: 1.0,
        saturation: 1.0,
        keys: vec![
            EqKey::new(
                Seconds::from_integer(0),
                Ease::Linear,
                EqParams {
                    brightness: 0.5,
                    contrast: 1.0,
                    saturation: 1.0,
                    temperature: 4000.0,
                    tint: -0.2,
                    highlights: 0.1,
                    shadows: -0.3,
                },
            ),
            EqKey::new(
                Seconds::from_integer(1),
                Ease::Linear,
                EqParams {
                    brightness: 0.0,
                    contrast: 1.0,
                    saturation: 1.0,
                    temperature: 6500.0,
                    tint: 0.0,
                    highlights: 0.0,
                    shadows: 0.0,
                },
            ),
        ],
        origin: Seconds::from_integer(0),
        temperature: 6500.0,
        tint: 0.0,
        highlights: 0.0,
        shadows: 0.0,
    });
    let mut app = App::new(p, temp_project_path("eq-key-colour"));
    app.loaded = true;
    app.playhead = 0.0;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, enter());
    let text = grid(&app, 120, 8);
    for want in ["t 4000K", "tint -0.20", "hi 0.10", "sh -0.30"] {
        assert!(text.contains(want), "missing {want:?}:\n{text}");
    }
    handle_key(&mut app, &fake, enter());
    {
        let Mode::Fx(st) = &app.mode else {
            panic!("form expected, got {:?}", app.mode);
        };
        let form = st.form.as_ref().expect("form");
        let labels: Vec<&str> = form.fields.iter().map(|f| f.label).collect();
        assert_eq!(
            labels,
            [
                "time s",
                "brightness",
                "contrast",
                "saturation",
                "temperature K",
                "tint",
                "highlights",
                "shadows"
            ]
        );
        assert!(form.fields.iter().all(|f| f.value.is_empty()));
    }
    for (jump, value) in [('k', "5000"), ('i', "0.25"), ('h', "-0.2"), ('d', "0.3")] {
        handle_key(&mut app, &fake, key(jump));
        for c in value.chars() {
            handle_key(&mut app, &fake, key(c));
        }
    }
    handle_key(&mut app, &fake, enter());
    assert!(matches!(app.mode, Mode::EffectKeys(_)));
    let clip = clip_by_id(&app.project, 1).expect("clip");
    let Effect::Eq { keys, .. } = &clip.effects[0] else {
        panic!("eq");
    };
    assert_eq!(keys[0].brightness, 0.5);
    assert_eq!(keys[0].temperature, 5000.0);
    assert_eq!(keys[0].tint, 0.25);
    assert_eq!(keys[0].highlights, -0.2);
    assert_eq!(keys[0].shadows, 0.3);
    assert_eq!(keys[1].temperature, 6500.0);
    assert_eq!(keys[1].tint, 0.0);
}

#[test]
fn a_adds_edits_and_moves_a_key_on_a_static_offset() {
    use nle_core::timeline::OffsetParams;
    let mut p = asset_project();
    let TimelineSegment::Clip(clip) = &mut p.timeline.tracks[0].segments[0] else {
        panic!("fixture clip");
    };
    clip.effects.push(Effect::offset(10.0, -5.0));
    let mut app = App::new(p, temp_project_path("offset-keys"));
    app.loaded = true;
    app.playhead = 1.0;
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key('x'));
    handle_key(&mut app, &fake, key('K'));
    assert!(matches!(app.mode, Mode::EffectKeys(_)), "{:?}", app.mode);
    assert!(grid(&app, 80, 8).contains("no keys yet"));

    // `a` snapshots the offset's resolved values at the playhead.
    handle_key(&mut app, &fake, key('a'));
    assert_eq!(app.message, "offset key added");
    let clip = clip_by_id(&app.project, 1).expect("clip");
    let Effect::Offset { keys, .. } = &clip.effects[0] else {
        panic!("offset");
    };
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].at, Seconds::from_integer(1));

    // Enter opens the offset-key form (time/x/y); edit x to -20.
    handle_key(&mut app, &fake, enter());
    let Mode::Fx(st) = &app.mode else {
        panic!("form expected, got {:?}", app.mode);
    };
    assert_eq!(st.form.as_ref().expect("form").kind, "offset key");
    handle_key(&mut app, &fake, key('x'));
    for c in "-20".chars() {
        handle_key(&mut app, &fake, key(c));
    }
    handle_key(&mut app, &fake, enter());
    assert!(matches!(app.mode, Mode::EffectKeys(_)), "{:?}", app.mode);
    let clip = clip_by_id(&app.project, 1).expect("clip");
    let Effect::Offset { keys, .. } = &clip.effects[0] else {
        panic!("offset");
    };
    assert_eq!(
        keys[0].params,
        OffsetParams { x: -20.0, y: -5.0 },
        "edited key keeps its resolved y"
    );

    // Right/Left nudge the key one frame and keep it selected.
    handle_key(&mut app, &fake, left());
    let clip = clip_by_id(&app.project, 1).expect("clip");
    let Effect::Offset { keys, .. } = &clip.effects[0] else {
        panic!("offset");
    };
    assert_eq!(keys[0].at, Seconds::new(29, 30));
    assert!(
        app.message.contains("offset key moved to"),
        "{}",
        app.message
    );
}
