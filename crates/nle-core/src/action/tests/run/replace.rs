//! `ReplaceRange`, explicit insertion ids and annotation retarget/deferral.

use crate::Document;
use crate::annotation::{Anchor, AnnotationKind, ClipPoint};
use crate::edit::{EditError, History};
use crate::project::ProjectError;
use crate::timeline::{
    CropKey, Ease, Effect, Segment, TrackKind, Transition, TransitionKind, TransitionSource,
};

use super::*;

fn clip_at(project: &Project, timeline_start: f64, dur: f64) -> Segment {
    let asset = project.media[0].id;
    Segment::Clip(Clip::new(
        0,
        asset,
        Seconds::new((timeline_start * 30.0) as i64, 30),
        Seconds::new(((timeline_start + dur) * 30.0) as i64, 30),
    ))
}

fn set_track_sync(p: &mut Project, track: usize, sync: bool) {
    let tr = &mut p.timeline.tracks[track];
    assert_eq!(tr.kind, TrackKind::Video);
    tr.sync = sync;
}

#[test]
fn replace_range_replaces_an_interval_and_preserves_a_surviving_clip_id() {
    let mut p = fixture(); // gap 0..1, clip #1 1..4, gap 4..6, clip #2 6..8
    let mut h = History::default();
    let asset = p.media[0].id;
    let pieces = vec![
        Segment::Clip(Clip::new(
            7,
            asset,
            Seconds::from_integer(0),
            Seconds::from_integer(2),
        )),
        Segment::Clip(Clip::new(
            8,
            asset,
            Seconds::from_integer(2),
            Seconds::from_integer(3),
        )),
    ];
    let out = run_action(
        &mut p,
        &mut h,
        &mut None,
        &Action::ReplaceRange {
            track: 0,
            start: 1.0,
            end: 4.0,
            segments: pieces.clone(),
        },
        1.0,
    )
    .expect("replace range applies");
    assert!(out.changed);
    assert_eq!(h.depth(), 1, "replace range is one undo entry");
    let segs = &p.timeline.video_track().unwrap().segments;
    assert!(
        matches!(&segs[1], Segment::Clip(c) if c.id == 7),
        "the payload id is kept: {segs:?}"
    );
    assert!(matches!(&segs[2], Segment::Clip(c) if c.id == 8));
    assert!(
        matches!(&segs[4], Segment::Clip(c) if c.id == 2),
        "the surviving clip keeps its id: {segs:?}"
    );
    assert_eq!(
        p.timeline.video_track().unwrap().end(),
        Seconds::from_integer(8)
    );
    h.undo(&mut p).unwrap();
    assert_eq!(
        p.timeline.video_track().unwrap().segments,
        fixture().timeline.video_track().unwrap().segments
    );
}

#[test]
fn replace_range_syncs_only_opted_in_tracks_and_clamps_source_tails() {
    let mut p = fixture();
    let mut h = History::default();
    // Two extra video tracks: one synced follower, one local opt-out.
    let synced = p.timeline.add_track(TrackKind::Video);
    let local = p.timeline.add_track(TrackKind::Video);
    assert_eq!((synced, local), (1, 2));
    let follower = clip_at(&p, 0.0, 8.0);
    let mut follower = follower;
    if let Segment::Clip(c) = &mut follower {
        c.id = 10;
    }
    let mut local_clip = follower.clone();
    if let Segment::Clip(c) = &mut local_clip {
        c.id = 11;
    }
    p.timeline.tracks[synced].segments = vec![follower];
    p.timeline.tracks[local].segments = vec![local_clip.clone()];
    set_track_sync(&mut p, synced, true);
    set_track_sync(&mut p, local, false);

    // Shrink the base range [1,4] (clip #1) to a 1 s gap: delta -2, and the
    // synced follower loses the excess tail [2,4] while the local track
    // keeps its whole clip.
    run_action(
        &mut p,
        &mut h,
        &mut None,
        &Action::ReplaceRange {
            track: 0,
            start: 1.0,
            end: 4.0,
            segments: vec![Segment::Gap(Gap {
                duration: Seconds::from_integer(1),
            })],
        },
        1.0,
    )
    .unwrap();
    assert_eq!(p.timeline.tracks[0].end(), Seconds::from_integer(6));
    assert_eq!(
        p.timeline.tracks[synced].end(),
        Seconds::from_integer(6),
        "the synced track ripples with the base shrink"
    );
    assert_eq!(
        p.timeline.tracks[local].segments,
        vec![local_clip],
        "a sync-off track stays local"
    );
    assert!(
        p.timeline.tracks[synced]
            .segments
            .iter()
            .any(|s| matches!(s, Segment::Clip(c) if c.asset_in == Seconds::from_integer(4))),
        "the follower removed [2,4] from its clip: {:?}",
        p.timeline.tracks[synced].segments
    );

    // Clamping: an explicit clip tail beyond the asset's 10 s probe is pulled
    // back to the media end, not saved past EOF.
    let long = Segment::Clip(Clip {
        id: 20,
        asset: p.media[0].id,
        asset_in: Seconds::from_integer(8),
        asset_out: Seconds::from_integer(12),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    });
    let mut doc = Document::new(fixture());
    let batch = doc
        .edit_actions(
            &[Action::ReplaceRange {
                track: 0,
                start: 6.0,
                end: 8.0,
                segments: vec![long],
            }],
            0.0,
            &mut None,
        )
        .expect("the clamped replace applies");
    assert!(
        !batch.warnings.is_empty(),
        "the clamp warning reaches the caller: {batch:?}"
    );
    let tail = match &doc.project().timeline.video_track().unwrap().segments[3] {
        Segment::Clip(c) => c,
        other => panic!("expected the clamped clip, got {other:?}"),
    };
    assert_eq!(tail.id, 20);
    assert!(
        tail.asset_out <= doc.project().media[0].duration().unwrap(),
        "the source tail is clamped to the media: {}",
        tail.asset_out
    );
}

#[test]
fn replace_range_rejects_an_invalid_crop_key_before_any_mutation() {
    let mut p = fixture();
    let before = p.clone();
    let mut h = History::default();
    let bad_crop = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 50.0,
        h: 50.0,
        keys: vec![CropKey::of(
            Seconds::from_integer(2),
            10.0,
            0.0,
            150.0,
            100.0,
            Ease::Linear,
        )],
        origin: Seconds::from_integer(0),
    };
    let bad = Segment::Clip(Clip::new(
        9,
        p.media[0].id,
        Seconds::from_integer(0),
        Seconds::from_integer(2),
    ));
    let bad = match bad {
        Segment::Clip(mut c) => {
            c.effects = vec![bad_crop];
            Segment::Clip(c)
        }
        _ => unreachable!(),
    };
    let err = run_action(
        &mut p,
        &mut h,
        &mut None,
        &Action::ReplaceRange {
            track: 0,
            start: 1.0,
            end: 4.0,
            segments: vec![bad],
        },
        0.0,
    )
    .unwrap_err();
    assert!(matches!(err, EditError::InvalidEffect(_)), "{err}");
    assert_eq!(p, before, "the refusal mutated nothing");
    assert_eq!(h.depth(), 0, "no history entry was recorded");
}

#[test]
fn explicit_insertion_ids_chain_inside_one_batch_and_refuse_duplicates() {
    let mut doc = Document::new(fixture());
    let asset = doc.project().media[0].id;
    let pasted = Segment::Clip(Clip {
        id: 42,
        asset,
        asset_in: Seconds::from_integer(4),
        asset_out: Seconds::from_integer(5),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    });
    let effect = Effect::eq(-0.2, 1.0, 1.0);
    let batch = doc
        .edit_actions(
            &[
                Action::Paste {
                    track: 0,
                    at: 8.0,
                    ripple: true,
                    segment: Some(pasted.clone()),
                },
                Action::AddEffect {
                    track: 0,
                    clip: 42,
                    effect: effect.clone(),
                    index: None,
                },
            ],
            0.0,
            &mut None,
        )
        .expect("the batch targets the explicit clip id");
    assert!(batch.outcome.changed);
    assert_eq!(doc.depth(), 1, "one undo entry for paste + effect");
    let segs = &doc.project().timeline.video_track().unwrap().segments;
    let created = segs
        .iter()
        .find_map(|s| match s {
            Segment::Clip(c) if c.id == 42 => Some(c),
            _ => None,
        })
        .expect("clip #42 exists");
    assert_eq!(created.effects, vec![effect]);

    let revision = doc.revision();
    let depth = doc.depth();
    let duplicate = Segment::Clip(Clip {
        id: 42,
        ..match pasted.clone() {
            Segment::Clip(c) => c,
            _ => unreachable!(),
        }
    });
    let err = doc
        .edit_actions(
            &[Action::Paste {
                track: 0,
                at: 0.0,
                ripple: true,
                segment: Some(duplicate),
            }],
            0.0,
            &mut None,
        )
        .unwrap_err();
    assert!(
        matches!(
            err,
            EditError::Project(ProjectError::SegmentDuplicate(1, 42))
        ),
        "{err}"
    );
    assert_eq!(doc.revision(), revision, "refused batch leaves revision");
    assert_eq!(doc.depth(), depth, "refused batch leaves history");

    // Zero still allocates a fresh id, and u32::MAX is reserved.
    let mut fresh = match pasted.clone() {
        Segment::Clip(c) => c,
        _ => unreachable!(),
    };
    fresh.id = 0;
    doc.edit_actions(
        &[Action::Paste {
            track: 0,
            at: 0.0,
            ripple: true,
            segment: Some(Segment::Clip(fresh.clone())),
        }],
        0.0,
        &mut None,
    )
    .expect("id 0 allocates");
    fresh.id = u32::MAX;
    let reserved = doc
        .edit_actions(
            &[Action::Paste {
                track: 0,
                at: 0.0,
                ripple: true,
                segment: Some(Segment::Clip(fresh)),
            }],
            0.0,
            &mut None,
        )
        .unwrap_err();
    assert!(
        matches!(reserved, EditError::InvalidSegment(_)),
        "{reserved}"
    );
}

#[test]
fn replace_range_clamped_shrink_keeps_a_synced_follower_aligned() {
    let mut p = fixture();
    let mut h = History::default();
    let synced = p.timeline.add_track(TrackKind::Video);
    let follower = Segment::Clip(Clip {
        id: 10,
        asset: p.media[0].id,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(8),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    });
    p.timeline.tracks[synced].segments = vec![follower];
    set_track_sync(&mut p, synced, true);
    // Nominal 2 s (9..11) clamps to 1 s (9..10) against the 10 s probe, so
    // the real shrink is 2 s: the follower must match the clamped base.
    let overlong = Segment::Clip(Clip {
        id: 20,
        asset: p.media[0].id,
        asset_in: Seconds::from_integer(9),
        asset_out: Seconds::from_integer(11),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    });
    run_action(
        &mut p,
        &mut h,
        &mut None,
        &Action::ReplaceRange {
            track: 0,
            start: 1.0,
            end: 4.0,
            segments: vec![overlong],
        },
        1.0,
    )
    .expect("the clamped replacement applies");
    let base_end = p.timeline.tracks[0].end();
    let synced_end = p.timeline.tracks[synced].end();
    assert_eq!(base_end, Seconds::from_integer(6));
    assert_eq!(
        synced_end, base_end,
        "the follower matches the clamped master"
    );
    assert!(
        p.timeline.tracks[synced].segments.iter().any(
            |segment| matches!(segment, Segment::Clip(c) if c.asset_in == Seconds::from_integer(4))
        ),
        "the follower removed the clamped excess tail: {:?}",
        p.timeline.tracks[synced].segments
    );
}

#[test]
fn replace_range_refuses_invalid_or_duplicate_transition_side_effects() {
    let asset = fixture().media[0].id;
    let transition_with = |effects: Vec<Effect>| {
        Segment::Transition(Transition {
            id: 51,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Clip {
                asset,
                src_in: Seconds::from_integer(0),
                src_out: Seconds::from_integer(1),
                effects,
                owner: None,
            },
            b: TransitionSource::Clip {
                asset,
                src_in: Seconds::from_integer(0),
                src_out: Seconds::from_integer(1),
                effects: Vec::new(),
                owner: None,
            },
        })
    };
    let clip_payload = Segment::Clip(Clip::new(
        52,
        asset,
        Seconds::from_integer(0),
        Seconds::from_integer(1),
    ));
    let bad_crop = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 50.0,
        h: 50.0,
        keys: vec![CropKey::of(
            Seconds::from_integer(0),
            10.0,
            0.0,
            150.0,
            100.0,
            Ease::Linear,
        )],
        origin: Seconds::from_integer(0),
    };
    for (effects, expect_invalid) in [
        (vec![bad_crop], true),
        (
            vec![Effect::eq(0.0, 1.0, 1.0), Effect::eq(0.0, 1.0, 1.0)],
            false,
        ),
    ] {
        let mut p = fixture();
        let before = p.clone();
        let mut h = History::default();
        let err = run_action(
            &mut p,
            &mut h,
            &mut None,
            &Action::ReplaceRange {
                track: 0,
                start: 1.0,
                end: 4.0,
                segments: vec![
                    clip_payload.clone(),
                    transition_with(effects),
                    clip_payload.clone(),
                ],
            },
            0.0,
        )
        .unwrap_err();
        if expect_invalid {
            assert!(matches!(err, EditError::InvalidEffect(_)), "{err}");
        } else {
            assert!(matches!(err, EditError::DuplicateEffect(51, "eq")), "{err}");
        }
        assert_eq!(p, before, "refused before any mutation");
        assert_eq!(h.depth(), 0);
    }
}

#[test]
fn replace_range_explicit_id_is_not_stolen_by_a_split_piece() {
    let mut p = fixture(); // next_clip_id is 3
    let before = p.clone();
    let payload = Segment::Clip(Clip {
        id: 3,
        asset: p.media[0].id,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(1),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    });
    let mut h = History::default();
    let out = run_action(
        &mut p,
        &mut h,
        &mut None,
        &Action::ReplaceRange {
            track: 0,
            start: 1.0,
            // Ends inside clip #1, so its surviving right split wants a new id.
            end: 2.5,
            segments: vec![payload],
        },
        1.0,
    )
    .expect("the split piece must skip the payload's explicit id");
    assert!(out.changed);
    let clips: Vec<u32> = p
        .timeline
        .video_track()
        .unwrap()
        .segments
        .iter()
        .filter_map(|segment| match segment {
            Segment::Clip(c) => Some(c.id),
            _ => None,
        })
        .collect();
    assert!(clips.contains(&3), "payload clip #3 landed: {clips:?}");
    assert!(clips.contains(&4), "the split piece took id #4: {clips:?}");
    assert_ne!(p, before);
}

#[test]
fn replace_range_refuses_a_range_that_overlaps_a_transition() {
    for (start, end) in [(2.5, 4.5), (2.0, 5.0)] {
        let mut p = fixture();
        let mut h = History::default();
        run_action(
            &mut p,
            &mut h,
            &mut None,
            &Action::Transition {
                track: 0,
                at: 4.0,
                kind: Some(TransitionKind::Dissolve),
                len: Some(crate::action::TransitionLen::Frames(30)),
            },
            0.0,
        )
        .expect("the fixture gets a blend at [3,4)");
        assert_eq!(h.depth(), 1);
        let before = p.clone();
        let err = run_action(
            &mut p,
            &mut h,
            &mut None,
            &Action::ReplaceRange {
                track: 0,
                start,
                end,
                segments: vec![Segment::Gap(Gap {
                    duration: Seconds::from_integer(1),
                })],
            },
            0.0,
        )
        .unwrap_err();
        assert!(matches!(err, EditError::Transition), "{err}");
        assert_eq!(p, before, "the blend and neighbours are untouched");
        assert_eq!(h.depth(), 1, "no history entry for the refusal");
    }
}

#[test]
fn replace_range_reanchors_a_trailing_blend_at_the_splice() {
    let mut p = fixture();
    let a = p.media[0].id;
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip::new(
            1,
            a,
            Seconds::from_integer(0),
            Seconds::from_integer(4),
        )),
        Segment::Clip(Clip::new(
            2,
            a,
            Seconds::from_integer(4),
            Seconds::from_integer(8),
        )),
    ];
    let mut h = History::default();
    let blend = edit::add_transition(
        &p,
        0,
        4.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, blend, 0).unwrap();
    let splice = p.timeline.video_track().unwrap().start_of(2);
    let end = p.timeline.video_track().unwrap().end();
    let payload = Segment::Clip(Clip::new(
        0,
        a,
        Seconds::from_integer(5),
        Seconds::from_integer(7),
    ));
    let depth = h.depth();
    let out = run_action(
        &mut p,
        &mut h,
        &mut None,
        &Action::ReplaceRange {
            track: 0,
            start: crate::time::secs_f64(&splice),
            end: crate::time::secs_f64(&end),
            segments: vec![payload],
        },
        0.0,
    )
    .expect("the replacement re-anchors the trailing blend");
    assert!(out.changed, "{}", out.desc);
    assert_eq!(h.depth(), depth + 1, "replace range is one undo entry");
    let segs = &p.timeline.video_track().unwrap().segments;
    assert!(
        matches!(&segs[..], [Segment::Clip(left), Segment::Transition(blend), Segment::Clip(right)]
            if left.id == 1
                && matches!(&blend.b, TransitionSource::Clip {
                    asset,
                    src_in,
                    src_out,
                    ..
                } if *asset == a
                    && *src_in == Seconds::from_integer(4)
                    && *src_out == Seconds::from_integer(5))
                && right.asset_in == Seconds::from_integer(5)
                && right.asset_out == Seconds::from_integer(7)),
        "the trailing blend re-anchors its b side to the payload's pre-roll: {segs:?}"
    );
    assert_eq!(
        p.timeline.video_track().unwrap().end(),
        Seconds::from_integer(6)
    );
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
}

#[test]
fn replace_range_refuses_a_transition_only_span_left_without_owner() {
    let mut p = fixture();
    let a = p.media[0].id;
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Transition(Transition {
            id: 2,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::FadeBlack,
            a: TransitionSource::Black,
            b: TransitionSource::Clip {
                asset: a,
                src_in: Seconds::from_integer(0),
                src_out: Seconds::from_integer(1),
                effects: Vec::new(),
                owner: None,
            },
        }),
        crate::testing::clip(1, a, 1, 4),
    ];
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let before = p.clone();
    let mut h = History::default();
    let err = run_action(
        &mut p,
        &mut h,
        &mut None,
        &Action::ReplaceRange {
            track: 0,
            start: 1.0,
            end: 4.0,
            segments: Vec::new(),
        },
        0.0,
    )
    .unwrap_err();
    assert!(matches!(err, EditError::Transition), "{err}");
    assert_eq!(p, before, "the fade and its neighbour are untouched");
    assert_eq!(h.depth(), 0, "no history entry for the refusal");
}

#[test]
fn a_retarget_before_the_edit_cannot_reference_a_new_clip_id() {
    let mut doc = Document::new(fixture());
    let note = Anchor::Timeline {
        start: ClipPoint {
            clip: 1,
            source: Seconds::new(5, 2),
        },
        end: ClipPoint {
            clip: 1,
            source: Seconds::new(5, 2),
        },
    };
    let id = doc
        .add_annotation(AnnotationKind::Note { text: "pin".into() }, note, 0)
        .unwrap();
    let before = doc.project().clone();
    let new_piece = Anchor::Timeline {
        start: ClipPoint {
            clip: 3,
            source: Seconds::new(5, 2),
        },
        end: ClipPoint {
            clip: 3,
            source: Seconds::new(5, 2),
        },
    };
    let err = doc
        .edit_actions(
            &[
                Action::AnnotationRetarget {
                    id,
                    anchor: new_piece,
                },
                Action::Split { track: 0, at: 2.5 },
            ],
            0.0,
            &mut None,
        )
        .unwrap_err();
    let message = err.to_string();
    assert!(message.contains(&format!("annotation #{id}")), "{message}");
    assert!(message.contains("clip #3 not found"), "{message}");
    assert_eq!(doc.project(), &before);
}

#[test]
fn replace_range_rejects_a_transition_payload_at_its_edge() {
    let mut doc = Document::new(fixture());
    let asset = doc.project().media[0].id;
    let transition = Segment::Transition(Transition {
        id: 51,
        dur: Seconds::from_integer(1),
        kind: TransitionKind::Dissolve,
        a: TransitionSource::Clip {
            asset,
            src_in: Seconds::from_integer(0),
            src_out: Seconds::from_integer(1),
            effects: Vec::new(),
            owner: None,
        },
        b: TransitionSource::Clip {
            asset,
            src_in: Seconds::from_integer(0),
            src_out: Seconds::from_integer(1),
            effects: Vec::new(),
            owner: None,
        },
    });
    let before = doc.project().clone();
    let err = doc
        .edit_actions(
            &[Action::ReplaceRange {
                track: 0,
                start: 0.0,
                end: 1.0,
                segments: vec![transition],
            }],
            0.0,
            &mut None,
        )
        .unwrap_err();
    assert!(matches!(err, EditError::RangeTransition), "{err}");
    assert_eq!(doc.project(), &before);
}

#[test]
fn a_batch_that_shortens_a_clip_refuses_a_dangling_annotation_until_retargeted() {
    let mut doc = Document::new(fixture());
    // Clip #1 is timeline 1..4, source 0..3; pin a note at source 2.5.
    let note = Anchor::Timeline {
        start: ClipPoint {
            clip: 1,
            source: Seconds::new(5, 2),
        },
        end: ClipPoint {
            clip: 1,
            source: Seconds::new(5, 2),
        },
    };
    let id = doc
        .add_annotation(AnnotationKind::Note { text: "pin".into() }, note.clone(), 0)
        .expect("annotation");
    let before = doc.project().clone();
    let revision = doc.revision();
    let depth = doc.depth();

    // Split at timeline 2.5: left #1 keeps source 0..1.5, right #3 owns 2.5.
    let err = doc
        .edit_actions(&[Action::Split { track: 0, at: 2.5 }], 0.0, &mut None)
        .unwrap_err();
    let message = err.to_string();
    assert!(message.contains(&format!("annotation #{id}")), "{message}");
    assert!(message.contains("clip #1 has no media at"), "{message}");
    assert!(message.contains("2.5"), "{message}");
    assert_eq!(doc.project(), &before, "refusal is atomic");
    assert_eq!(doc.revision(), revision);
    assert_eq!(doc.depth(), depth);

    // With a retarget to the right piece the same batch lands as one step.
    let retarget = Anchor::Timeline {
        start: ClipPoint {
            clip: 3,
            source: Seconds::new(5, 2),
        },
        end: ClipPoint {
            clip: 3,
            source: Seconds::new(5, 2),
        },
    };
    doc.edit_actions(
        &[
            Action::Split { track: 0, at: 2.5 },
            Action::AnnotationRetarget {
                id,
                anchor: retarget.clone(),
            },
        ],
        0.0,
        &mut None,
    )
    .expect("split + retarget applies");
    assert_eq!(doc.depth(), depth + 1, "one undo entry");
    assert_eq!(doc.project().annotation(id).unwrap().anchor, retarget);
    assert!(doc.project().validate().is_ok());
    // Undo restores both the timeline and the old anchor in one step.
    doc.undo().unwrap();
    assert_eq!(doc.project().annotation(id).unwrap().anchor, note);
    assert_eq!(
        doc.project().timeline,
        before.timeline,
        "the pre-batch timeline is restored"
    );
}
