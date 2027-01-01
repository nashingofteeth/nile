//! Adjustment layers through the edit paths: add, split, trim (key origin),
//! delete/yank/paste, effects by shared id and typed refusals.

use super::super::*;
use super::*;
use crate::time::Seconds;
use crate::timeline::{AdjustmentSegment, CropKey, Ease, Effect, TrackKind, TransitionKind};

fn adjustment_project() -> Project {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Adjustment(AdjustmentSegment {
        id: 1,
        duration: Seconds::from_integer(4),
        effects: Vec::new(),
    })];
    p
}

fn keyed_crop() -> Effect {
    Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![CropKey::of(
            Seconds::from_integer(2),
            25.0,
            0.0,
            50.0,
            100.0,
            Ease::Linear,
        )],
        origin: Seconds::from_integer(0),
    }
}

fn adjustment_at(p: &Project, id: u32) -> &AdjustmentSegment {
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

fn adjustment_ids(p: &Project) -> Vec<u32> {
    p.timeline
        .video_track()
        .unwrap()
        .segments
        .iter()
        .filter_map(|s| match s {
            Segment::Adjustment(a) => Some(a.id),
            _ => None,
        })
        .collect()
}

#[test]
fn add_adjustment_ripples_in_empty_and_undoes_as_one_step() {
    let mut p = fixture();
    let before = p.clone();
    let mut h = History::default();
    let batch = add_adjustment_on(&p, 0, 1.0, Seconds::from_integer(1)).unwrap();
    let desc = batch.desc.clone();
    assert!(desc.contains("add adjustment"), "{desc}");
    h.apply(&mut p, batch, 0).unwrap();
    let track = p.timeline.video_track().unwrap();
    let segment = track
        .segments
        .iter()
        .find_map(|s| match s {
            Segment::Adjustment(a) => Some(a.clone()),
            _ => None,
        })
        .expect("an adjustment layer");
    assert_eq!(segment.id, 3, "fresh id after clips #1 and #2");
    assert_eq!(segment.duration, Seconds::from_integer(1));
    assert!(segment.effects.is_empty(), "starts with an empty stack");
    assert_eq!(p.timeline.end(), Seconds::from_integer(6), "rippled by 1 s");
    p.invariants().unwrap();

    h.undo(&mut p).unwrap();
    assert_eq!(p.timeline, before.timeline);
    h.redo(&mut p).unwrap();
    assert_eq!(adjustment_ids(&p), vec![3]);
    assert_eq!(p.timeline.end(), Seconds::from_integer(6));
}

#[test]
fn add_adjustment_refuses_audio_tracks_and_bad_durations() {
    let mut p = adjustment_project();
    let ai = p.timeline.add_track(TrackKind::Audio);
    assert!(matches!(
        add_adjustment_on(&p, ai, 0.0, Seconds::from_integer(1)),
        Err(EditError::AdjustmentNeedsVideo)
    ));
    for bad in [Seconds::from_integer(0), Seconds::from_integer(-1)] {
        assert!(matches!(
            add_adjustment_on(&p, 0, 0.0, bad),
            Err(EditError::InvalidAdjustment(_))
        ));
    }
    let before = p.clone();
    let mut h = History::default();
    let batch = add_adjustment_on(&p, 0, 0.0, Seconds::from_integer(1)).unwrap();
    assert!(h.apply(&mut p, batch, 0).is_ok());
    // The original frame rate still governs snapping and validity.
    assert!(p.validate().is_ok());
    assert_ne!(p.timeline, before.timeline);
}

#[test]
fn validation_rejects_bad_adjustment_segments() {
    let mut p = adjustment_project();
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Adjustment(AdjustmentSegment {
        id: 1,
        duration: Seconds::from_integer(0),
        effects: Vec::new(),
    })];
    assert!(p.validate().is_err(), "non-positive duration");

    let mut p = adjustment_project();
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Adjustment(AdjustmentSegment {
        id: 1,
        duration: Seconds::new(1, 60),
        effects: Vec::new(),
    })];
    assert!(p.validate().is_err(), "sub-frame duration at 30 fps");

    let mut p = adjustment_project();
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Adjustment(AdjustmentSegment {
        id: 1,
        duration: Seconds::from_integer(2),
        effects: vec![
            Effect::crop(0.0, 0.0, 10.0, 10.0),
            Effect::scale(2000.0, 100.0),
        ],
    })];
    assert!(p.validate().is_err(), "out-of-range effect");

    let mut p = adjustment_project();
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Adjustment(AdjustmentSegment {
        id: 1,
        duration: Seconds::from_integer(2),
        effects: vec![Effect::Crop {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
            keys: vec![
                CropKey::of(Seconds::new(3, 2), 0.0, 0.0, 50.0, 50.0, Ease::Linear),
                CropKey::of(Seconds::new(1, 2), 0.0, 0.0, 50.0, 50.0, Ease::Linear),
            ],
            origin: Seconds::from_integer(0),
        }],
    })];
    assert!(p.validate().is_err(), "unsorted keyframes");

    let mut p = adjustment_project();
    let (asset, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .unwrap();
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip::new(
            1,
            asset,
            Seconds::from_integer(0),
            Seconds::from_integer(2),
        )),
        Segment::Adjustment(AdjustmentSegment {
            id: 1,
            duration: Seconds::from_integer(2),
            effects: Vec::new(),
        }),
    ];
    assert!(matches!(
        p.validate(),
        Err(ProjectError::SegmentDuplicate(1, 1))
    ));

    let mut p = adjustment_project();
    let ai = p.timeline.add_track(TrackKind::Audio);
    p.timeline.tracks[ai].segments = vec![Segment::Adjustment(AdjustmentSegment {
        id: 2,
        duration: Seconds::from_integer(1),
        effects: Vec::new(),
    })];
    assert!(matches!(
        p.validate(),
        Err(ProjectError::Timeline(TimelineError::Corrupt(msg))) if msg.contains("audio track")
    ));
}

#[test]
fn adjustment_survives_project_and_history_serialization() {
    let mut p = adjustment_project();
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Adjustment(AdjustmentSegment {
        id: 1,
        duration: Seconds::from_integer(4),
        effects: vec![keyed_crop()],
    })];
    let json = serde_json::to_string_pretty(&p).unwrap();
    assert!(json.contains("\"Adjustment\""), "{json}");
    let back: Project = serde_json::from_str(&json).unwrap();
    assert_eq!(p, back);
    assert_eq!(crate::project::PROJECT_VERSION, 38);

    let change = Change::Track(TrackChange {
        sequence: 1,
        track: 0,
        before: vec![crate::edit::Atom::Gap {
            duration: Seconds::from_integer(4),
        }],
        after: vec![crate::edit::Atom::Adjustment {
            id: 1,
            duration: Seconds::from_integer(4),
            effects: vec![keyed_crop()],
        }],
        annotations_before: Vec::new(),
        annotations_after: Vec::new(),
        desc: "add adjustment".into(),
        playhead: 0,
        provenance: crate::provenance::Provenance {
            actor: crate::Actor::Human,
            at: 0,
        },
    });
    let text = serde_json::to_string(&change).unwrap();
    assert!(text.contains("Adjustment"), "{text}");
    let round: Change = serde_json::from_str(&text).unwrap();
    assert_eq!(round, change);
    assert_eq!(HISTORY_VERSION, 41);
}

#[test]
fn splitting_keyed_adjustment_keeps_both_halves_time_aligned_with_fresh_right_id() {
    let mut p = adjustment_project();
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Adjustment(AdjustmentSegment {
        id: 1,
        duration: Seconds::from_integer(4),
        effects: vec![keyed_crop()],
    })];
    let original = adjustment_at(&p, 1).clone();
    let mut h = History::default();
    let batch = split_on(&p, 0, 1.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let left = adjustment_at(&p, 1);
    let right = adjustment_at(&p, 2);
    assert_eq!(left.duration, Seconds::from_integer(1));
    assert_eq!(right.duration, Seconds::from_integer(3));
    assert_eq!(right.id, 2, "fresh id for the right half");
    assert_eq!(left.effects[0].origin(), Seconds::from_integer(0));
    assert_eq!(right.effects[0].origin(), Seconds::from_integer(1));
    assert_eq!(
        left.effects[0].at(Seconds::new(1, 2)),
        original.effects[0].at(Seconds::new(1, 2))
    );
    assert_eq!(
        right.effects[0].at(Seconds::from_integer(0)),
        original.effects[0].at(Seconds::from_integer(1))
    );
    assert_eq!(
        right.effects[0].at(Seconds::new(3, 2)),
        original.effects[0].at(Seconds::new(5, 2))
    );
    p.invariants().unwrap();
    h.undo(&mut p).unwrap();
    assert_eq!(adjustment_ids(&p), vec![1]);
    h.redo(&mut p).unwrap();
    assert_eq!(adjustment_ids(&p), vec![1, 2]);
}

#[test]
fn trim_adjustment_shifts_head_key_origin_and_clamps_to_one_frame() {
    let mut p = adjustment_project();
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Adjustment(AdjustmentSegment {
        id: 1,
        duration: Seconds::from_integer(4),
        effects: vec![keyed_crop()],
    })];
    let mut h = History::default();
    let batch = trim_in_on(&p, 0, 1.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert!(matches!(segs[0], Segment::Gap(_)), "trim-in leaves a gap");
    let adj = adjustment_at(&p, 1);
    assert_eq!(adj.duration, Seconds::from_integer(3));
    assert_eq!(adj.effects[0].origin(), Seconds::from_integer(1));
    assert_eq!(
        adj.effects[0].at(Seconds::from_integer(0)),
        keyed_crop().at(Seconds::from_integer(1))
    );
    assert_eq!(p.timeline.end(), Seconds::from_integer(4));

    // Trim-out keeps the origin and leaves a gap after the shortened layer.
    let batch = trim_out_on(&p, 0, 3.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let adj = adjustment_at(&p, 1);
    assert_eq!(adj.duration, Seconds::from_integer(2));
    assert_eq!(adj.effects[0].origin(), Seconds::from_integer(1));
    assert_eq!(p.timeline.end(), Seconds::from_integer(4));

    // Driving the in edge to the far edge stops at one frame rather than
    // deleting the layer.
    let batch = trim_in_on(&p, 0, 2.99).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert!(adjustment_at(&p, 1).duration >= Seconds::new(1, 30));
}

#[test]
fn delete_yank_and_paste_adjustments() {
    let mut p = adjustment_project();
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Adjustment(AdjustmentSegment {
        id: 1,
        duration: Seconds::from_integer(2),
        effects: vec![Effect::eq(0.2, 1.0, 1.0)],
    })];
    let mut h = History::default();
    let batch = delete_segment_on(&p, 0, 0, false).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert!(matches!(
        p.timeline.video_track().unwrap().segments[0],
        Segment::Gap(_)
    ));
    h.undo(&mut p).unwrap();
    assert_eq!(adjustment_ids(&p), vec![1]);

    let snapshot = Segment::Adjustment(adjustment_at(&p, 1).clone());
    let batch = paste_ripple_on(&p, 0, &snapshot, 2.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(adjustment_ids(&p), vec![1, 2]);
    assert_eq!(
        adjustment_at(&p, 2).effects,
        snapshot_adjustment(&snapshot).effects
    );

    let batch = delete_segment_on(&p, 0, 0, true).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(adjustment_ids(&p), vec![2]);
    p.invariants().unwrap();
}

fn snapshot_adjustment(seg: &Segment) -> &AdjustmentSegment {
    let Segment::Adjustment(a) = seg else {
        panic!("adjustment")
    };
    a
}

#[test]
fn adjustment_refuses_speed_extend_and_transition() {
    let mut p = TestProject::new().with_fps("30");
    let asset = p.add_media("/media/red.mp4", probe_report("10"));
    p.project_mut().timeline.video_track_mut().unwrap().segments = vec![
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
    let p = p.into_project();
    assert!(matches!(
        set_speed_on(&p, 0, 1, Seconds::new(2, 1)),
        Err(EditError::AdjustmentSpeed)
    ));
    assert!(matches!(
        extend_edge_on(&p, 0, 1, false, 2.5),
        Err(EditError::AdjustmentExtend)
    ));
    for at in [0.0, 2.0] {
        assert!(
            matches!(
                add_transition_on(
                    &p,
                    0,
                    at,
                    TransitionKind::Dissolve,
                    Seconds::from_integer(1)
                ),
                Err(EditError::AdjustmentTransition) | Err(EditError::NoClip)
            ),
            "transition at {at} must refuse an adjustment side"
        );
    }
    assert!(matches!(
        add_transition_on(
            &p,
            0,
            2.0,
            TransitionKind::Dissolve,
            Seconds::from_integer(1)
        ),
        Err(EditError::AdjustmentTransition)
    ));
}

#[test]
fn effects_actions_resolve_adjustment_by_shared_id() {
    let mut p = adjustment_project();
    let mut h = History::default();
    let batch = add_effect_on(&p, 0, 1, Effect::eq(0.2, 1.0, 1.0)).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(adjustment_at(&p, 1).effects.len(), 1);

    let crop = keyed_crop();
    let batch = add_effect_on(&p, 0, 1, crop.clone()).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(
        adjustment_at(&p, 1).effects,
        vec![Effect::eq(0.2, 1.0, 1.0), crop.clone()]
    );

    // Replacing a keyed row with a static effect drops keys → refused.
    assert!(matches!(
        add_effect_on(&p, 0, 1, Effect::crop(0.0, 0.0, 100.0, 100.0)),
        Err(EditError::EffectKeysWouldBeLost("crop"))
    ));
    let batch = replace_effect_on(&p, 0, 1, 0, Effect::eq(-0.1, 1.2, 0.8)).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(adjustment_at(&p, 1).effects[0], Effect::eq(-0.1, 1.2, 0.8));

    let batch = remove_effect_on(&p, 0, 1, Some(1)).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(
        adjustment_at(&p, 1).effects,
        vec![Effect::eq(-0.1, 1.2, 0.8)]
    );
    let batch = clear_effects_on(&p, 0, 1).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert!(adjustment_at(&p, 1).effects.is_empty());

    // Invalid effects are refused at the edit boundary too.
    assert!(matches!(
        add_effect_on(&p, 0, 1, Effect::scale(0.0, 100.0)),
        Err(EditError::InvalidEffect(_))
    ));
    // Text still refuses effects.
    let mut text = adjustment_project();
    text.timeline.video_track_mut().unwrap().segments =
        vec![Segment::Text(crate::timeline::TextSegment {
            id: 1,
            duration: Seconds::from_integer(1),
            text: "T".into(),
            style: Default::default(),
        })];
    assert!(matches!(
        add_effect_on(&text, 0, 1, Effect::eq(0.0, 1.0, 1.0)),
        Err(EditError::TextEffects)
    ));
}
