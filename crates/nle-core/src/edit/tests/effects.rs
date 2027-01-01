use super::super::*;
use super::*;
use crate::time::Seconds;
use crate::timeline::{CropKey, Ease, Effect, Track, crop_passes};

// A transition renders its neighbours' material, so each side carries a
// copy of that neighbour's effects; effect edits keep the copies in sync,
// and undo restores both in one step.
#[test]
fn a_transition_side_follows_its_neighbours_effects() {
    let eq = Effect::eq(0.2, 1.0, 1.0);
    let crop = Effect::Crop {
        x: 10.0,
        y: 0.0,
        w: 100.0 - 10.0 - 10.0,
        h: 100.0 - 0.0 - 0.0,
        keys: Vec::new(),
        origin: Seconds::from_integer(0),
    };
    let mut p = clip_pair(); // C1 0..3, C2 3..6
    for seg in &mut p.timeline.video_track_mut().unwrap().segments {
        if let Segment::Clip(c) = seg {
            c.effects = vec![eq.clone()];
        }
    }
    let mut h = History::default();
    let batch = add_transition_on(
        &p,
        0,
        3.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();

    let sides = |p: &Project| match &p.timeline.video_track().unwrap().segments[1] {
        Segment::Transition(t) => (t.a.clone(), t.b.clone()),
        other => panic!("expected the blend, got {other:?}"),
    };
    let effects = |side: &TransitionSource| match side {
        TransitionSource::Clip { effects, .. } => effects.clone(),
        TransitionSource::Black => panic!("expected a clip side"),
    };
    let (a, b) = sides(&p);
    assert_eq!(effects(&a), vec![eq.clone()], "a copies the preceding clip");
    assert_eq!(effects(&b), vec![eq.clone()], "b copies the following clip");

    // The following clip's head side follows an edit…
    let batch = add_effect_on(&p, 0, 2, crop.clone()).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let (_, b) = sides(&p);
    assert_eq!(effects(&b), vec![eq.clone(), crop.clone()]);

    // …and a clear empties it.
    let batch = clear_effects_on(&p, 0, 2).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let (_, b) = sides(&p);
    assert!(effects(&b).is_empty(), "cleared with the clip");

    // The preceding clip's tail side follows too, and undo removes the
    // effect from the clip *and* the side in one step.
    let batch = add_effect_on(&p, 0, 1, crop.clone()).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let (a, _) = sides(&p);
    assert_eq!(effects(&a), vec![eq.clone(), crop.clone()]);

    h.undo(&mut p).unwrap();
    let (a, _) = sides(&p);
    assert_eq!(effects(&a), vec![eq.clone()], "undo restored the side too");

    // Editing a row in place syncs the transition side in the same batch.
    let batch = replace_effect_on(&p, 0, 1, 0, crop.clone()).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let (a, _) = sides(&p);
    assert_eq!(effects(&a), vec![crop], "the tail side follows the edit");
    h.undo(&mut p).unwrap();
    let (a, _) = sides(&p);
    assert_eq!(effects(&a), vec![eq], "one undo restores the side");
}

/// Every edit that rebuilds a clip carries its effect list over —
/// trimming, splitting, gap-inserting and the paste sweep used to reset
/// it, so a `:effect` on a clip vanished on the next edit.
#[test]
fn splitting_a_keyed_clip_rebases_the_right_half() {
    let mut p = clip_pair();
    if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        c.effects = vec![Effect::Crop {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
            keys: vec![
                CropKey::of(Seconds::new(1, 2), 0.0, 0.0, 100.0, 100.0, Ease::Linear),
                CropKey::of(Seconds::new(3, 2), 50.0, 0.0, 50.0, 50.0, Ease::Linear),
            ],
            origin: Seconds::from_integer(0),
        }];
    }
    let mut h = History::default();
    let batch = split_on(&p, 0, 1.5).unwrap();
    h.apply(&mut p, batch, 0).unwrap();

    let track = p.timeline.video_track().unwrap();
    let Segment::Clip(left) = &track.segments[0] else {
        panic!("left clip");
    };
    let Segment::Clip(right) = &track.segments[1] else {
        panic!("right clip");
    };
    // The left half must not hold the previous key: at 1.4 s the original
    // pass had interpolated 45 % between keys, and the cut window is 50.
    let left_at = crop_passes(&left.effects[0], left.duration())
        .last()
        .expect("the left half keeps its final pass")
        .window_at(Seconds::new(7, 5));
    assert_eq!(left_at.x, 45.0, "the left half renders the original ramp");

    let Effect::Crop { keys, origin, .. } = &right.effects[0] else {
        panic!("crop");
    };
    assert_eq!(
        *origin,
        Seconds::new(3, 2),
        "the right half advances the origin to the cut"
    );
    assert_eq!(keys.len(), 2, "the authored keys survive the split");
    assert_eq!(keys[0].at, Seconds::new(1, 2));
    assert_eq!(keys[1].at, Seconds::new(3, 2));
    let left_end = crop_passes(&left.effects[0], left.duration())
        .last()
        .expect("the left half keeps its final pass")
        .window_at(left.duration());
    let right_head = right.effects[0]
        .crop_window_at(Seconds::from_integer(0), right.duration())
        .expect("the right crop samples its head");
    assert_eq!(
        (left_end.x, left_end.y),
        (right_head.x, right_head.y),
        "both halves meet at the same cut window"
    );
}

#[test]
fn splitting_between_keys_keeps_the_left_keys_and_meets_at_the_cut() {
    let mut p = clip_pair();
    if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        c.effects = vec![Effect::Crop {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
            keys: vec![
                CropKey::of(Seconds::new(1, 2), 0.0, 0.0, 50.0, 50.0, Ease::Linear),
                CropKey::of(Seconds::new(3, 2), 50.0, 0.0, 50.0, 50.0, Ease::Linear),
            ],
            origin: Seconds::from_integer(0),
        }];
    }
    let mut h = History::default();
    let batch = split_on(&p, 0, 1.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();

    let track = p.timeline.video_track().unwrap();
    let Segment::Clip(left) = &track.segments[0] else {
        panic!("left clip");
    };
    let Segment::Clip(right) = &track.segments[1] else {
        panic!("right clip");
    };
    let Effect::Crop { keys, .. } = &left.effects[0] else {
        panic!("crop");
    };
    assert_eq!(keys.len(), 2, "a left cut keeps the authored keys");
    assert_eq!(keys[0].at, Seconds::new(1, 2));
    assert_eq!(keys[1].at, Seconds::new(3, 2));
    let left_end = crop_passes(&left.effects[0], left.duration())
        .last()
        .expect("the left half keeps its final pass")
        .window_at(left.duration());
    assert_eq!(
        left_end.x, 25.0,
        "the shortened pass samples the authored ramp at the cut"
    );
    let Effect::Crop { keys, origin, .. } = &right.effects[0] else {
        panic!("crop");
    };
    assert_eq!(
        *origin,
        Seconds::from_integer(1),
        "the origin moves to the cut"
    );
    assert_eq!(keys.len(), 2, "the authored keys are untouched");
    assert_eq!(
        right.effects[0]
            .crop_window_at(Seconds::from_integer(0), right.duration())
            .expect("the right crop samples its head")
            .x,
        25.0,
        "the right half starts on the same authored value"
    );
}

#[test]
fn trimming_the_head_keeps_the_authored_keys_valid() {
    let mut p = clip_pair();
    if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        c.effects = vec![Effect::Crop {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
            keys: vec![
                CropKey::of(
                    Seconds::from_integer(1),
                    0.0,
                    0.0,
                    100.0,
                    100.0,
                    Ease::Linear,
                ),
                CropKey::of(
                    Seconds::from_integer(2),
                    50.0,
                    0.0,
                    50.0,
                    50.0,
                    Ease::Linear,
                ),
            ],
            origin: Seconds::from_integer(0),
        }];
    }
    let mut h = History::default();
    // Cut inside the size-step pass: the pass keeps w/h 100 while x moves,
    // so the sampled 25 % head would overhang the frame.
    let batch = trim_in_on(&p, 0, 1.5).unwrap();
    h.apply(&mut p, batch, 0).unwrap();

    let clip = p
        .timeline
        .video_track()
        .unwrap()
        .segments
        .iter()
        .find_map(|seg| match seg {
            Segment::Clip(c) if c.id == 1 => Some(c),
            _ => None,
        })
        .expect("trimmed clip");
    let Effect::Crop { keys, origin, .. } = &clip.effects[0] else {
        panic!("crop");
    };
    assert_eq!(
        *origin,
        Seconds::new(3, 2),
        "the trimmed head is an origin, not a rewritten key"
    );
    assert_eq!(keys.len(), 2, "the authored keys are untouched");
    assert_eq!(keys[0].at, Seconds::from_integer(1));
    assert_eq!(keys[1].at, Seconds::from_integer(2));
    assert_eq!(
        clip.effects[0].validation_error(),
        None,
        "kept keys stay valid"
    );
}

#[test]
fn inserting_into_a_keyed_clip_cuts_both_remainders() {
    let mut p = clip_pair();
    if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        c.asset_out = Seconds::from_integer(4);
        c.effects = vec![Effect::Crop {
            x: 0.0,
            y: 0.0,
            w: 50.0,
            h: 50.0,
            keys: vec![
                CropKey::of(Seconds::from_integer(0), 0.0, 0.0, 50.0, 50.0, Ease::Linear),
                CropKey::of(
                    Seconds::from_integer(4),
                    50.0,
                    0.0,
                    50.0,
                    50.0,
                    Ease::Linear,
                ),
            ],
            origin: Seconds::from_integer(0),
        }];
    }
    let payload = [Segment::Gap(Gap {
        duration: Seconds::from_integer(1),
    })];
    let mut h = History::default();
    let batch = insert_segments_on(&p, 0, 2.0, &payload).unwrap();
    h.apply(&mut p, batch, 0).unwrap();

    let track = p.timeline.video_track().unwrap();
    let Segment::Clip(left) = &track.segments[0] else {
        panic!("left clip");
    };
    let Segment::Clip(right) = &track.segments[2] else {
        panic!("right clip after the inserted gap");
    };
    let left_at = crop_passes(&left.effects[0], left.duration())
        .last()
        .expect("left half keeps its final pass")
        .window_at(Seconds::new(19, 10));
    assert_eq!(left_at.x, 23.75, "the left half keeps the original ramp");
    let Effect::Crop { keys, origin, .. } = &right.effects[0] else {
        panic!("crop");
    };
    assert_eq!(
        *origin,
        Seconds::from_integer(2),
        "the origin moves to the cut"
    );
    assert_eq!(keys.len(), 2, "the authored keys survive the insert");
    assert_eq!(
        right.effects[0]
            .crop_window_at(Seconds::from_integer(0), right.duration())
            .expect("the right crop samples its head")
            .x,
        25.0,
        "the right half starts on the cut window"
    );
}

#[test]
fn trimming_the_tail_cuts_the_animation_instead_of_compressing_it() {
    let mut p = clip_pair();
    if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        c.asset_out = Seconds::from_integer(2);
        c.effects = vec![Effect::Crop {
            x: 0.0,
            y: 0.0,
            w: 50.0,
            h: 50.0,
            keys: vec![
                CropKey::of(Seconds::from_integer(0), 0.0, 0.0, 50.0, 50.0, Ease::Linear),
                CropKey::of(
                    Seconds::from_integer(2),
                    50.0,
                    0.0,
                    50.0,
                    50.0,
                    Ease::Linear,
                ),
            ],
            origin: Seconds::from_integer(0),
        }];
    }
    let mut h = History::default();
    let batch = trim_out_on(&p, 0, 1.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();

    let Segment::Clip(clip) = &p.timeline.video_track().unwrap().segments[0] else {
        panic!("the trimmed clip stays first");
    };
    assert_eq!(clip.duration(), Seconds::from_integer(1));
    let Effect::Crop { keys, .. } = &clip.effects[0] else {
        panic!("crop");
    };
    assert_eq!(keys.len(), 2, "a tail cut keeps the authored keys");
    assert_eq!(keys[1].at, Seconds::from_integer(2));
    let window = crop_passes(&clip.effects[0], clip.duration())
        .last()
        .expect("the shortened clip still renders")
        .window_at(Seconds::new(1, 2));
    assert!(
        (window.x - 12.5).abs() < 1e-9,
        "0.5 s keeps the original 0→2 ramp (12.5 %), not a 0→1 compression \
         (25 %): {window:?}"
    );
}

#[test]
fn trimming_the_head_moves_the_origin_not_the_keys() {
    let mut p = clip_pair();
    if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        c.effects = vec![Effect::Crop {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
            keys: vec![
                CropKey::of(
                    Seconds::from_integer(1),
                    0.0,
                    0.0,
                    100.0,
                    100.0,
                    Ease::Linear,
                ),
                CropKey::of(
                    Seconds::from_integer(2),
                    50.0,
                    0.0,
                    50.0,
                    50.0,
                    Ease::Linear,
                ),
            ],
            origin: Seconds::from_integer(0),
        }];
    }
    let mut h = History::default();
    let batch = trim_in_on(&p, 0, 0.5).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let clip = p
        .timeline
        .video_track()
        .unwrap()
        .segments
        .iter()
        .find_map(|seg| match seg {
            Segment::Clip(c) if c.id == 1 => Some(c),
            _ => None,
        })
        .expect("trimmed clip");
    let Effect::Crop { keys, origin, .. } = &clip.effects[0] else {
        panic!("crop");
    };
    assert_eq!(*origin, Seconds::new(1, 2), "the origin moves to the trim");
    assert_eq!(keys.len(), 2, "no key is inserted or shifted");
    assert_eq!(keys[0].at, Seconds::from_integer(1));
    assert_eq!(keys[1].at, Seconds::from_integer(2));
    assert_eq!(keys[1].x, 50.0);
}

#[test]
fn a_keyed_crop_composes_with_other_effects() {
    let mut p = clip_pair();
    let keyed = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![CropKey::of(
            Seconds::from_integer(1),
            10.0,
            0.0,
            90.0,
            100.0,
            Ease::Linear,
        )],
        origin: Seconds::from_integer(0),
    };
    if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        c.effects = vec![keyed.clone()];
    }

    // A different kind stacks in order beside a keyed crop; no exclusivity.
    let stacked = add_effect_on(&p, 0, 1, Effect::eq(0.25, 1.0, 1.0)).unwrap();
    let mut q = p.clone();
    History::default().apply(&mut q, stacked, 0).unwrap();
    let clip = q.timeline.video_track().unwrap().segments[0].clone();
    let Segment::Clip(clip) = clip else {
        panic!("clip")
    };
    assert_eq!(clip.effects.len(), 2, "keyed crop + eq stack");
    assert_eq!(clip.effects[0].kind(), "crop");
    assert_eq!(clip.effects[1].kind(), "eq");
    assert!(clip.effects[0].is_keyed());
    assert!(matches!(
        add_effect_on(
            &p,
            0,
            1,
            Effect::Crop {
                x: 10.0,
                y: 0.0,
                w: 80.0,
                h: 100.0,
                keys: Vec::new(),
                origin: Seconds::from_integer(0),
            }
        ),
        Err(EditError::EffectKeysWouldBeLost("crop"))
    ));
    assert!(matches!(
        add_transition_on(
            &p,
            0,
            3.0,
            TransitionKind::Dissolve,
            Seconds::from_integer(1)
        ),
        Err(EditError::KeyedCropTransition(1))
    ));

    // Replacing the keyed crop with another keyed crop is allowed.
    let mut next = keyed;
    if let Effect::Crop { keys, .. } = &mut next {
        keys[0].x = 5.0;
    }
    assert!(add_effect_on(&p, 0, 1, next).is_ok());
}

#[test]
fn edits_preserve_per_clip_effects() {
    let eff = Effect::scale(10.0, 10.0);
    let set_effects = |p: &mut Project| {
        for seg in &mut p.timeline.video_track_mut().unwrap().segments {
            if let Segment::Clip(c) = seg {
                c.effects = vec![eff.clone()];
            }
        }
    };
    let clip_effects = |p: &Project| {
        p.timeline
            .video_track()
            .unwrap()
            .segments
            .iter()
            .filter_map(|s| match s {
                Segment::Clip(c) => Some(c.effects.clone()),
                Segment::Gap(_)
                | Segment::Transition(_)
                | Segment::Text(_)
                | Segment::Adjustment(_)
                | Segment::Sequence(_) => None,
            })
            .collect::<Vec<Vec<Effect>>>()
    };
    let applied = |p: &Project, batch: Batch| {
        let mut q = p.clone();
        History::default().apply(&mut q, batch, 0).unwrap();
        q
    };
    let only = vec![eff.clone()];

    // `c` — both halves of the split keep the effect.
    let mut p = fixture();
    set_effects(&mut p);
    let q = applied(&p, split(&p, 1.0).unwrap());
    assert_eq!(
        clip_effects(&q),
        vec![only.clone(), only.clone(), only.clone()],
        "split"
    );

    // `i` / `o` — the trimmed clip keeps it.
    assert_eq!(
        clip_effects(&applied(&p, trim_in(&p, 0.5).unwrap())),
        vec![only.clone(), only.clone()],
        "trim in"
    );
    assert_eq!(
        clip_effects(&applied(&p, trim_out(&p, 1.0).unwrap())),
        vec![only.clone(), only.clone()],
        "trim out"
    );

    // `_` — the split head and tail both keep it.
    let q = applied(&p, insert_gap(&p, 1.0, 3).unwrap());
    assert_eq!(
        clip_effects(&q),
        vec![only.clone(), only.clone(), only.clone()],
        "insert gap"
    );

    // `p` — the sweep leaves a pasted clip (its own list) and a remainder
    // that keeps the target clip's effect.
    let asset = match &p.timeline.video_track().unwrap().segments[0] {
        Segment::Clip(c) => c.asset,
        _ => unreachable!(),
    };
    let snapshot = Segment::Clip(Clip::new(
        9,
        asset,
        Seconds::from_integer(0),
        Seconds::new(1, 2),
    ));
    let q = applied(&p, paste(&p, &snapshot, 1.0).unwrap());
    let got = clip_effects(&q);
    assert_eq!(got.len(), 4, "left piece, paste, remainder, clip #2");
    assert_eq!(got[0], only);
    assert!(got[1].is_empty(), "the pasted clip carries its own list");
    assert_eq!(got[2], vec![eff.clone()], "the swept remainder keeps it");
    assert_eq!(got[3], vec![eff.clone()]);

    // `:purge` — the snapped clip keeps it.
    let track = Track {
        kind: TrackKind::Video,
        muted: false,
        sync: true,
        segments: vec![
            Segment::Clip(Clip {
                id: 1,
                asset,
                asset_in: Seconds::from_integer(0),
                asset_out: Seconds::from_integer(2),
                speed: Seconds::from_integer(1),
                effects: vec![eff.clone()],
                link: None,
            }),
            Segment::Gap(Gap {
                duration: Seconds::new(1, 100), // a stump, dropped
            }),
        ],
    };
    let (cleaned, dropped) = purge_stumps(&track, Seconds::from_integer(30));
    assert_eq!(dropped, 1);
    match &cleaned[0] {
        Segment::Clip(c) => assert_eq!(c.effects, vec![eff.clone()], "purge"),
        s => panic!("expected a clip, got {s:?}"),
    }
}

// `add_effect` is the first-video-track wrapper; the `_on` form refuses a
// track whose clips the graph never applies effects to.
#[test]
fn effects_are_refused_on_an_audio_track() {
    let mut p = fixture();
    let batch = add_effect(&p, 1, Effect::scale(2.0, 2.0)).unwrap();
    assert!(batch.desc.contains("clip #1"), "{}", batch.desc);

    let ai = p.timeline.add_track(TrackKind::Audio);
    p.timeline.tracks[ai].segments = vec![Segment::Clip(Clip::new(
        9,
        1,
        Seconds::from_integer(0),
        Seconds::from_integer(2),
    ))];
    assert!(matches!(
        add_effect_on(&p, ai, 9, Effect::scale(2.0, 2.0)),
        Err(EditError::EffectsNeedVideo)
    ));
}

// One effect per kind: re-adding a kind replaces the row in place (same
// index, one undo step) instead of stacking a second copy.
#[test]
fn adding_the_same_kind_replaces_the_previous_one() {
    let effects = |p: &Project| match &p.timeline.video_track().unwrap().segments[0] {
        Segment::Clip(c) => c.effects.clone(),
        other => panic!("expected a clip, got {other:?}"),
    };
    let mut p = fixture();
    let mut h = History::default();
    let eq = Effect::eq(0.1, 1.0, 1.0);
    let first = Effect::Crop {
        x: 10.0,
        y: 0.0,
        w: 100.0 - 10.0 - 0.0,
        h: 100.0 - 0.0 - 0.0,
        keys: Vec::new(),
        origin: Seconds::from_integer(0),
    };
    let second = Effect::Crop {
        x: 30.0,
        y: 0.0,
        w: 100.0 - 30.0 - 0.0,
        h: 100.0 - 0.0 - 0.0,
        keys: Vec::new(),
        origin: Seconds::from_integer(0),
    };
    for effect in [eq.clone(), first.clone()] {
        let batch = add_effect(&p, 1, effect).unwrap();
        h.apply(&mut p, batch, 0).unwrap();
    }
    assert_eq!(effects(&p), vec![eq.clone(), first.clone()]);

    let batch = add_effect(&p, 1, second.clone()).unwrap();
    assert!(batch.desc.contains("edit crop"), "{}", batch.desc);
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(
        effects(&p),
        vec![eq.clone(), second.clone()],
        "the crop row is replaced in place, after eq"
    );
    h.undo(&mut p).unwrap();
    assert_eq!(effects(&p), vec![eq, first]);
}

// `:effect rm` drops one effect (default: the last) and `:effect clear`
// drops the rest — each is one undo step, and both refuse an empty clip
// rather than recording a no-op.
#[test]
fn effects_can_be_removed_and_cleared() {
    let effects = |p: &Project| match &p.timeline.video_track().unwrap().segments[0] {
        Segment::Clip(c) => c.effects.clone(),
        other => panic!("expected a clip, got {other:?}"),
    };
    let scale = Effect::scale(2.0, 2.0);
    let crop = Effect::Crop {
        x: 10.0,
        y: 0.0,
        w: 100.0 - 10.0 - 10.0,
        h: 100.0 - 0.0 - 0.0,
        keys: Vec::new(),
        origin: Seconds::from_integer(0),
    };

    let mut p = fixture();
    let mut h = History::default();
    let batch = add_effect(&p, 1, scale.clone()).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let batch = add_effect(&p, 1, crop.clone()).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(effects(&p), vec![scale.clone(), crop.clone()]);

    // An explicit index drops that row (0-based), and the notice names it.
    let batch = remove_effect_on(&p, 0, 1, Some(0)).unwrap();
    assert!(batch.desc.contains("scale"), "{}", batch.desc);
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(effects(&p), vec![crop.clone()]);

    // `None` drops the last, and an empty list is an error.
    let batch = remove_effect_on(&p, 0, 1, None).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert!(effects(&p).is_empty());
    assert!(matches!(
        remove_effect_on(&p, 0, 1, None),
        Err(EditError::NoEffects(1))
    ));
    assert!(matches!(
        remove_effect_on(&p, 0, 1, Some(3)),
        Err(EditError::EffectNotFound(1, 3))
    ));
    assert!(matches!(
        clear_effects_on(&p, 0, 1),
        Err(EditError::NoEffects(1))
    ));

    // Clear drops every row in one batch; undo restores them together.
    let batch = add_effect(&p, 1, crop.clone()).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let batch = add_effect(&p, 1, scale.clone()).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let batch = clear_effects_on(&p, 0, 1).unwrap();
    assert!(batch.desc.contains("2 effect"), "{}", batch.desc);
    h.apply(&mut p, batch, 0).unwrap();
    assert!(effects(&p).is_empty());
    h.undo(&mut p).unwrap();
    assert_eq!(effects(&p), vec![crop.clone(), scale.clone()]);

    // Replacing a row is one batch; undo restores the old effect. A row
    // may swap to a kind no other row holds, but a rewrite into a kind
    // another row already holds is refused — one effect per kind runs
    // in reverse too (`add_effect_on` replaces in place; stacking a
    // second scale and silently orphaning the crop is the failure,
    // and the CLI's `--index` is the only path that changes kinds).
    assert!(matches!(
        replace_effect_on(&p, 0, 1, 0, scale.clone()),
        Err(EditError::DuplicateEffect(1, "scale"))
    ));
    let eq = Effect::eq(0.0, 1.0, 1.0);
    let batch = replace_effect_on(&p, 0, 1, 0, eq.clone()).unwrap();
    assert!(batch.desc.contains("edit eq"), "{}", batch.desc);
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(effects(&p), vec![eq, scale.clone()]);
    h.undo(&mut p).unwrap();
    assert_eq!(effects(&p), vec![crop, scale]);
    assert!(matches!(
        replace_effect_on(&p, 0, 1, 5, Effect::scale(50.0, 50.0)),
        Err(EditError::EffectNotFound(1, 5))
    ));
}

#[test]
fn split_trim_and_paste_refuse_overflowing_keyed_origin() {
    let mut p = clip_pair(); // Clip #1 [0..3), Clip #2 [3..6)
    let keyed = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![CropKey::of(
            Seconds::from_integer(1),
            0.0,
            0.0,
            100.0,
            100.0,
            Ease::Linear,
        )],
        origin: Seconds::new(1, i64::MAX),
    };
    if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        c.effects = vec![keyed.clone()];
    }
    let before = p.clone();
    assert!(matches!(split_on(&p, 0, 1.5), Err(EditError::TooLong(_))));
    assert!(matches!(trim_in_on(&p, 0, 1.5), Err(EditError::TooLong(_))));
    let payload = Segment::Clip(Clip {
        id: 99,
        asset: 1,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::new(1, 2),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    });
    assert!(matches!(
        paste_on(&p, 0, &payload, 1.5),
        Err(EditError::TooLong(_))
    ));
    assert_eq!(p, before, "refused edits leave the project untouched");
}

#[test]
fn split_and_insert_refuse_extreme_speed_source_overflow() {
    let mut p = clip_pair(); // Clip #1 [0..3), Clip #2 [3..6)
    let tiny = Seconds::new(1, i64::MAX);
    if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        c.asset_in = Seconds::from_integer(0);
        c.asset_out = tiny;
        c.speed = tiny;
    }
    let before = p.clone();
    assert!(matches!(split_on(&p, 0, 0.5), Err(EditError::TooLong(_))));
    assert!(matches!(split_all(&p, 0.5), Err(EditError::TooLong(_))));
    assert!(matches!(
        insert_gap_on(&p, 0, 0.5, 1),
        Err(EditError::TooLong(_))
    ));
    let payload = Segment::Gap(Gap {
        duration: Seconds::new(1, 30),
    });
    assert!(matches!(
        paste_ripple_on(&p, 0, &payload, 0.5),
        Err(EditError::TooLong(_))
    ));
    assert!(matches!(
        insert_segments_on(&p, 0, 0.5, &[payload]),
        Err(EditError::TooLong(_))
    ));
    assert_eq!(p, before, "refused splits leave the project untouched");
}

#[test]
fn split_refuses_keyed_origin_past_timeline_limit() {
    let mut p = clip_pair();
    if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        c.effects = vec![Effect::Crop {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
            keys: vec![CropKey::of(
                Seconds::from_integer(1),
                0.0,
                0.0,
                100.0,
                100.0,
                Ease::Linear,
            )],
            origin: Seconds::from_integer(crate::timeline::MAX_TIMELINE_SECONDS - 1),
        }];
    }
    assert!(matches!(split_on(&p, 0, 1.5), Err(EditError::TooLong(_))));
}
