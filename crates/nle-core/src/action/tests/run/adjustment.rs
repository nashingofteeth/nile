//! Adjustment layers through the action catalog: add, effects/keyframes by
//! shared id, typed refusals and undo/redo.

use super::*;
use crate::time::Seconds;
use crate::timeline::{AdjustmentSegment, CropKey, Ease, Effect};

fn adjustment_only() -> Project {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Adjustment(AdjustmentSegment {
        id: 1,
        duration: Seconds::from_integer(4),
        effects: Vec::new(),
    })];
    p
}

fn adjustment(p: &Project, id: u32) -> &AdjustmentSegment {
    p.timeline
        .video_track()
        .unwrap()
        .segments
        .iter()
        .find_map(|s| match s {
            Segment::Adjustment(a) if a.id == id => Some(a),
            _ => None,
        })
        .expect("adjustment")
}

fn add(at: f64, len: crate::action::AdjustmentLen) -> Action {
    Action::AddAdjustment { track: 0, at, len }
}

#[test]
fn add_adjustment_frames_and_seconds_ripple_and_undo() {
    let mut p = fixture();
    let mut reg = None;
    let mut h = History::default();
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &add(2.0, crate::action::AdjustmentLen::Frames(30)),
        2.0,
    )
    .unwrap();
    assert!(out.changed, "{out:?}");
    let segs = &p.timeline.video_track().unwrap().segments;
    let adj = segs
        .iter()
        .find_map(|s| match s {
            Segment::Adjustment(a) => Some(a.clone()),
            _ => None,
        })
        .expect("adjustment");
    assert_eq!(adj.id, 3, "fresh id after clips #1 and #2");
    assert_eq!(adj.duration, Seconds::from_integer(1));
    assert!(adj.effects.is_empty());
    assert_eq!(p.timeline.end(), Seconds::from_integer(9), "rippled 1 s");
    p.invariants().unwrap();

    // Undo and redo restore the layer and its span.
    run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    assert!(
        p.timeline
            .video_track()
            .unwrap()
            .segments
            .iter()
            .all(|s| !matches!(s, Segment::Adjustment(_)))
    );
    assert_eq!(p.timeline.end(), Seconds::from_integer(8));
    run_action(&mut p, &mut h, &mut reg, &Action::Redo, 0.0).unwrap();
    assert_eq!(p.timeline.end(), Seconds::from_integer(9));

    // Seconds resolve against the project's frame grid.
    let mut p = adjustment_only();
    let mut h = History::default();
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &add(0.0, crate::action::AdjustmentLen::Seconds(0.5)),
        0.0,
    )
    .unwrap();
    assert!(out.changed);
    assert_eq!(adjustment(&p, 2).duration, Seconds::new(1, 2));
}

#[test]
fn add_adjustment_refusals_are_typed() {
    let mut p = fixture();
    let mut reg = None;
    let mut h = History::default();
    let mut audio = fixture();
    audio.timeline.add_track(TrackKind::Audio);
    let out = run_action(
        &mut audio,
        &mut h,
        &mut reg,
        &Action::AddAdjustment {
            track: 1,
            at: 0.0,
            len: crate::action::AdjustmentLen::Frames(30),
        },
        0.0,
    );
    assert!(
        matches!(out, Err(EditError::AdjustmentNeedsVideo)),
        "{out:?}"
    );
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &add(2.0, crate::action::AdjustmentLen::Frames(0)),
        2.0,
    );
    assert!(
        matches!(out, Err(EditError::InvalidAdjustment(_))),
        "{out:?}"
    );
    let mut no_fps = Project::new();
    let out = run_action(
        &mut no_fps,
        &mut h,
        &mut reg,
        &add(0.0, crate::action::AdjustmentLen::Frames(30)),
        0.0,
    );
    assert!(matches!(out, Err(EditError::NoFps)), "{out:?}");
    let before = p.clone();
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &add(2.0, crate::action::AdjustmentLen::Frames(0)),
        2.0,
    );
    assert!(out.is_err());
    assert_eq!(p.timeline, before.timeline, "a refused add changes nothing");
}

#[test]
fn effect_actions_and_keyframes_address_adjustment_by_id() {
    let mut p = adjustment_only();
    let mut reg = None;
    let mut h = History::default();
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::AddEffect {
            track: 0,
            clip: 1,
            effect: Effect::eq(0.1, 1.0, 1.0),
            index: None,
        },
        0.0,
    )
    .unwrap();
    assert!(out.changed, "{}", out.desc);
    assert_eq!(adjustment(&p, 1).effects, vec![Effect::eq(0.1, 1.0, 1.0)]);
    assert!(out.desc.contains("adjustment #1"), "{}", out.desc);

    // A keyed crop lands by id on the adjustment row; its authored key is
    // clip-local after the effect row exists.
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::AddEffect {
            track: 0,
            clip: 1,
            effect: Effect::crop(0.0, 0.0, 100.0, 100.0),
            index: None,
        },
        0.0,
    )
    .unwrap();
    assert!(out.changed);
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::EffectKey {
            track: 0,
            clip: 1,
            at: 1.0,
            params: EffectKeyParams::Crop {
                x: 25.0,
                y: 0.0,
                w: 50.0,
                h: 100.0,
            },
            ease: Ease::Smoothstep,
        },
        0.0,
    )
    .unwrap();
    assert!(out.changed, "{}", out.desc);
    let Effect::Crop { keys, .. } = &adjustment(&p, 1).effects[1] else {
        panic!("crop")
    };
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].at, Seconds::from_integer(1));
    assert_eq!(keys[0].x, 25.0);
    assert_eq!(keys[0].ease, Ease::Smoothstep);

    // Outside the adjustment span refuses typed.
    assert!(matches!(
        run_action(
            &mut p,
            &mut h,
            &mut reg,
            &Action::EffectKey {
                track: 0,
                clip: 1,
                at: 4.0,
                params: EffectKeyParams::Crop {
                    x: 0.0,
                    y: 0.0,
                    w: 100.0,
                    h: 100.0,
                },
                ease: Ease::Linear,
            },
            0.0,
        ),
        Err(EditError::EffectKeyOutside("crop"))
    ));

    // Remove and clear address the same id; undo restores.
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::RemoveEffect {
            track: 0,
            clip: 1,
            index: Some(1),
        },
        0.0,
    )
    .unwrap();
    assert_eq!(adjustment(&p, 1).effects.len(), 1);
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::ClearEffects { track: 0, clip: 1 },
        0.0,
    )
    .unwrap();
    assert!(adjustment(&p, 1).effects.is_empty());
    run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    assert_eq!(adjustment(&p, 1).effects.len(), 1);
    run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    assert_eq!(adjustment(&p, 1).effects.len(), 2);
    assert!(matches!(adjustment(&p, 1).effects[1], Effect::Crop { .. }));
    // Replacing a row by index works for an adjustment too.
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::AddEffect {
            track: 0,
            clip: 1,
            effect: Effect::scale(80.0, 80.0),
            index: Some(0),
        },
        0.0,
    )
    .unwrap();
    assert_eq!(adjustment(&p, 1).effects[0], Effect::scale(80.0, 80.0));
}

#[test]
fn adjustment_refuses_speed_extend_and_transition_actions() {
    let mut p = fixture();
    // Fixture: gap0..1, clip#1 1..4, gap4..6, clip#2 6..8.
    // Add an adjustment at 0 spanning 1 s (before the existing gap).
    let mut reg = None;
    let mut h = History::default();
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::AddAdjustment {
            track: 0,
            at: 0.0,
            len: crate::action::AdjustmentLen::Frames(30),
        },
        0.0,
    )
    .unwrap();
    let adj_id = p
        .timeline
        .video_track()
        .unwrap()
        .segments
        .iter()
        .find_map(|s| match s {
            Segment::Adjustment(a) => Some(a.id),
            _ => None,
        })
        .expect("adjustment");

    assert!(matches!(
        run_action(
            &mut p,
            &mut h,
            &mut reg,
            &Action::SetSpeed {
                track: 0,
                clip: adj_id,
                rate: Seconds::new(2, 1),
            },
            0.0,
        ),
        Err(EditError::AdjustmentSpeed)
    ));
    assert!(matches!(
        run_action(
            &mut p,
            &mut h,
            &mut reg,
            &Action::Extend {
                track: 0,
                target: Target::Clip(adj_id),
                edge: Edge::Out,
                to: 4.0,
                ripple: false,
            },
            0.0,
        ),
        Err(EditError::AdjustmentExtend)
    ));

    let mut one = Project::new();
    one.fps = Some(Seconds::from_integer(30));
    let (asset, _) = one
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .unwrap();
    one.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Adjustment(AdjustmentSegment {
            id: 1,
            duration: Seconds::from_integer(2),
            effects: Vec::new(),
        }),
        Segment::Clip(Clip::new(
            2,
            asset,
            Seconds::from_integer(0),
            Seconds::from_integer(2),
        )),
    ];
    let mut h = History::default();
    assert!(matches!(
        run_action(
            &mut one,
            &mut h,
            &mut reg,
            &Action::Transition {
                track: 0,
                at: 2.0,
                kind: None,
                len: None,
            },
            0.0,
        ),
        Err(EditError::AdjustmentTransition)
    ));
    // A keyed effect on an adjustment can be authored with any ease and is
    // valid through save/load.
    let effect = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![CropKey::of(
            Seconds::from_integer(1),
            10.0,
            0.0,
            50.0,
            50.0,
            Ease::Smoothstep,
        )],
        origin: Seconds::from_integer(0),
    };
    one.timeline.video_track_mut().unwrap().segments =
        vec![Segment::Adjustment(AdjustmentSegment {
            id: 1,
            duration: Seconds::from_integer(2),
            effects: vec![effect],
        })];
    one.validate().unwrap();
}
