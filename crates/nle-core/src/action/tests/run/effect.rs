//! Effect actions: add/replace/remove and crop-key validation.

use super::*;

// `--clip` finds the clip's own track: `effect` used to need an explicit
// `--track`, unlike delete/yank/speed.
#[test]
fn add_effect_finds_the_clips_own_track() {
    let mut p = fixture();
    let vi = p.timeline.add_track(TrackKind::Video);
    p.timeline.tracks[vi].segments = vec![Segment::Clip(Clip {
        id: 9,
        asset: 1,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(1),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    })];
    let mut reg = None;
    let out = run(
        &mut p,
        &mut reg,
        &Action::AddEffect {
            track: 0, // the default track; clip #9 lives on the second
            clip: 9,
            effect: Effect::Eq {
                brightness: 0.0,
                contrast: 1.0,
                saturation: 1.0,
            },
            index: None,
        },
    )
    .unwrap();
    assert!(out.changed, "{}", out.desc);
    match &p.timeline.tracks[vi].segments[0] {
        Segment::Clip(c) => assert_eq!(c.effects.len(), 1, "the effect landed"),
        other => panic!("expected a clip, got {other:?}"),
    }
}

// The effect a clip already holds builds a `before == after` replace. The
// model drops that op, so re-applying it is a no-op: no dead undo step, no
// redo cleared and no `manual_edits` bump. The TUI panel guards the gesture;
// the CLI and the add-another-of-same-kind path reach the model directly.
#[test]
fn reapplying_an_identical_effect_records_nothing() {
    let mut p = fixture();
    let mut reg = None;
    let mut h = History::default();
    let effect = Effect::Eq {
        brightness: 0.0,
        contrast: 1.0,
        saturation: 1.0,
    };
    let add = Action::AddEffect {
        track: 0,
        clip: 1,
        effect: effect.clone(),
        index: None,
    };
    let out = run_action(&mut p, &mut h, &mut reg, &add, 0.0).unwrap();
    assert!(out.changed, "{}", out.desc);
    assert_eq!(h.depth(), 1, "the first add is one undo step");
    let manual = p.sequence(p.active_id()).unwrap().manual_edits;

    let out = run_action(&mut p, &mut h, &mut reg, &add, 0.0).unwrap();
    assert!(!out.changed, "{}", out.desc);
    assert_eq!(h.depth(), 1, "the identical add records nothing");
    assert_eq!(
        p.sequence(p.active_id()).unwrap().manual_edits,
        manual,
        "the no-op does not bump manual_edits"
    );
    let Segment::Clip(c) = &p.timeline.tracks[0].segments[1] else {
        panic!("expected clip #1");
    };
    assert_eq!(c.effects.len(), 1, "the effect did not stack");

    // The explicit-index replace gesture reaches the same model op.
    let replace = Action::AddEffect {
        track: 0,
        clip: 1,
        effect,
        index: Some(0),
    };
    let out = run_action(&mut p, &mut h, &mut reg, &replace, 0.0).unwrap();
    assert!(!out.changed, "{}", out.desc);
    assert_eq!(h.depth(), 1, "the identical replace records nothing");
}

#[test]
fn a_crop_key_lands_on_the_authored_line_after_a_cut() {
    // Clip #1 sits at timeline 1..4. Its crop origin is 0.5 s (a split moved
    // the visible head), so the playhead at timeline 3.0 is local 2.0 and
    // authored 2.5: keys are stored on the authored line, not the local one.
    let mut p = fixture();
    if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[1] {
        c.effects = vec![Effect::Crop {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
            keys: vec![crate::timeline::CropKey {
                at: Seconds::from_integer(1),
                x: 0.0,
                y: 0.0,
                w: 100.0,
                h: 100.0,
                ease: crate::timeline::Ease::Linear,
            }],
            origin: Seconds::new(1, 2),
        }];
    }
    let mut reg = None;
    let out = run(
        &mut p,
        &mut reg,
        &Action::CropKey {
            track: 0,
            clip: 1,
            at: 3.0,
            x: 10.0,
            y: 0.0,
            w: 50.0,
            h: 100.0,
            ease: crate::timeline::Ease::Linear,
        },
    )
    .unwrap();
    assert!(out.changed, "{}", out.desc);
    let Segment::Clip(c) = &p.timeline.video_track().unwrap().segments[1] else {
        panic!("expected clip #1");
    };
    let Effect::Crop { keys, .. } = &c.effects[0] else {
        panic!("crop");
    };
    assert!(
        keys.iter().any(|key| key.at == Seconds::new(5, 2)),
        "the key is at authored 2.5 s: {keys:?}"
    );
}

#[test]
fn a_crop_key_in_a_head_extension_rebases_the_authored_line() {
    // Clip #1 sits at timeline 1..4. Its crop has a 0.5 s head extension
    // (origin -0.5) and one key at authored 0 (local 0.5). Authoring at the
    // visible head would be a negative authored offset; the line rebases to
    // the visible head instead, keeping the old key at the same local time.
    let mut p = fixture();
    if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[1] {
        c.effects = vec![Effect::Crop {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
            keys: vec![crate::timeline::CropKey {
                at: Seconds::from_integer(0),
                x: 30.0,
                y: 0.0,
                w: 50.0,
                h: 100.0,
                ease: crate::timeline::Ease::Linear,
            }],
            origin: Seconds::new(-1, 2),
        }];
    }
    let mut reg = None;
    let out = run(
        &mut p,
        &mut reg,
        &Action::CropKey {
            track: 0,
            clip: 1,
            at: 1.0,
            x: 10.0,
            y: 0.0,
            w: 50.0,
            h: 100.0,
            ease: crate::timeline::Ease::Linear,
        },
    )
    .unwrap();
    assert!(out.changed, "{}", out.desc);
    let Segment::Clip(c) = &p.timeline.video_track().unwrap().segments[1] else {
        panic!("expected clip #1");
    };
    let Effect::Crop { keys, origin, .. } = &c.effects[0] else {
        panic!("crop");
    };
    assert_eq!(
        *origin,
        Seconds::from_integer(0),
        "the line moved to the head"
    );
    assert!(
        keys.iter()
            .any(|key| key.at == Seconds::from_integer(0) && key.x == 10.0),
        "the new key lands at local 0: {keys:?}"
    );
    assert!(
        keys.iter()
            .any(|key| key.at == Seconds::new(1, 2) && key.x == 30.0),
        "the old key shifts with the line: {keys:?}"
    );
    let duration = c.duration();
    assert_eq!(
        c.effects[0]
            .crop_window_at(Seconds::new(1, 2), duration)
            .map(|w| w.x),
        Some(30.0),
        "the old key keeps its local time"
    );
}

#[test]
fn a_head_extension_rebase_refuses_an_overflowing_key() {
    let mut p = fixture();
    if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[1] {
        c.effects = vec![Effect::Crop {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
            keys: vec![crate::timeline::CropKey {
                at: Seconds::from_integer(i64::MAX),
                x: 30.0,
                y: 0.0,
                w: 50.0,
                h: 100.0,
                ease: crate::timeline::Ease::Linear,
            }],
            origin: Seconds::new(-1, 2),
        }];
    }
    let mut reg = None;
    let error = run(
        &mut p,
        &mut reg,
        &Action::CropKey {
            track: 0,
            clip: 1,
            at: 1.0,
            x: 10.0,
            y: 0.0,
            w: 50.0,
            h: 100.0,
            ease: crate::timeline::Ease::Linear,
        },
    )
    .expect_err("the overflow must refuse, not panic");
    assert!(
        error.to_string().contains("out of range"),
        "typed refusal: {error}"
    );
}

#[test]
fn a_crop_key_beside_a_blend_names_the_blend_before_asking_for_a_crop() {
    // C1 [0,2) · T [2,3) · C2 [3,5): keying C1 can never succeed, so the
    // message must not send the user to "add a crop first".
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    let clip = |id| {
        Segment::Clip(Clip {
            id,
            asset: a,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(2),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
        })
    };
    p.timeline.video_track_mut().unwrap().segments = vec![clip(1), clip(2)];
    let batch = edit::add_transition(
        &p,
        0,
        2.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    History::default().apply(&mut p, batch, 0).unwrap();

    let err = run(
        &mut p,
        &mut None,
        &Action::CropKey {
            track: 0,
            clip: 1,
            at: 0.5,
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
            ease: crate::timeline::Ease::Linear,
        },
    )
    .expect_err("a keyed crop can't sit beside a blend");
    assert!(matches!(err, EditError::KeyedCropTransition(1)), "{err}");
    assert!(!err.to_string().contains("add a crop first"), "{err}");
}

#[test]
fn add_effect_refuses_invalid_crop_keys_before_they_land() {
    let mut p = fixture();
    let mut reg = None;
    let crop = |keys| Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys,
        origin: Seconds::from_integer(0),
    };
    let key = |at: i64| crate::timeline::CropKey {
        at: Seconds::from_integer(at),
        x: 10.0,
        y: 0.0,
        w: 50.0,
        h: 100.0,
        ease: crate::timeline::Ease::Linear,
    };
    let add = |effect, index| Action::AddEffect {
        track: 0,
        clip: 1,
        effect,
        index,
    };

    // A negative key and an unsorted key are refused at the catalog boundary,
    // not just on save/load.
    for effect in [crop(vec![key(-1), key(1)]), crop(vec![key(2), key(1)])] {
        assert!(matches!(
            run(&mut p, &mut reg, &add(effect, None)),
            Err(EditError::InvalidEffect(_))
        ));
    }
    match &p.timeline.video_track().unwrap().segments[1] {
        Segment::Clip(c) => assert!(c.effects.is_empty(), "nothing landed"),
        other => panic!("expected clip #1, got {other:?}"),
    }

    // The replace path is a catalog write too (`index: Some`).
    run(
        &mut p,
        &mut reg,
        &add(
            Effect::Eq {
                brightness: 0.0,
                contrast: 1.0,
                saturation: 1.0,
            },
            None,
        ),
    )
    .unwrap();
    assert!(matches!(
        run(&mut p, &mut reg, &add(crop(vec![key(2), key(1)]), Some(0))),
        Err(EditError::InvalidEffect(_))
    ));
    match &p.timeline.video_track().unwrap().segments[1] {
        Segment::Clip(c) => {
            assert!(matches!(c.effects[0], Effect::Eq { .. }), "row unchanged")
        }
        other => panic!("expected clip #1, got {other:?}"),
    }
}
