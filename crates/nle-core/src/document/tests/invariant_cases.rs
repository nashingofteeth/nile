//! Fixed invariant cases: verifier rejections, deferred apply, transitions,
//! sync ripple/sync-off, overlay locality and range lift.

use super::invariants::seeded_document;
use super::*;
use crate::action::{Action, GapLen, TransitionLen};
use crate::edit::{Batch, EditOp, History};
use crate::timeline::{Effect, Gap, TransitionKind, TransitionSource};

fn transition_segment(id: u32, dur: i64, a: TransitionSource, b: TransitionSource) -> Segment {
    Segment::Transition(crate::timeline::Transition {
        id,
        dur: Seconds::from_integer(dur),
        kind: TransitionKind::Dissolve,
        a,
        b,
    })
}

fn clip_side(asset: u32, src_in: i64, src_out: i64, effects: Vec<Effect>) -> TransitionSource {
    TransitionSource::Clip {
        asset,
        src_in: Seconds::from_integer(src_in),
        src_out: Seconds::from_integer(src_out),
        effects,
        owner: None,
    }
}

fn project_with_base_segments(segments: Vec<Segment>) -> Project {
    let mut p = seeded_document().project().clone();
    p.timeline.video_track_mut().unwrap().segments = segments;
    // Keep only the base track so transition fixtures are not affected by
    // unrelated tracks from the seeded multi-track document.
    p.timeline.tracks.truncate(1);
    p
}

#[test]
fn verifier_rejects_seeded_violations() {
    // Out-of-media clip.
    let mut p = project_with_base_segments(vec![Segment::Clip(Clip::new(
        1,
        1,
        Seconds::from_integer(0),
        Seconds::from_integer(2),
    ))]);
    if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        c.asset_out = Seconds::from_integer(99);
    }
    let err = p.invariants().expect_err("clip past EOF must fail");
    assert!(err.to_string().contains("media bounds"), "{err}");

    // Adjacent gaps.
    let p = project_with_base_segments(vec![
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
    ]);
    let err = p.invariants().expect_err("adjacent gaps must fail");
    assert!(err.to_string().contains("adjacent gaps"), "{err}");

    // Transition asset mismatch.
    let p = project_with_base_segments(vec![
        Segment::Clip(Clip::new(
            1,
            1,
            Seconds::from_integer(0),
            Seconds::from_integer(2),
        )),
        transition_segment(
            2,
            1,
            clip_side(2, 2, 3, Vec::new()),
            TransitionSource::Black,
        ),
    ]);
    let err = p.invariants().expect_err("asset mismatch must fail");
    assert!(err.to_string().contains("does not match clip"), "{err}");

    // Transition rate mismatch.
    let p = project_with_base_segments(vec![
        Segment::Clip(Clip::new(
            1,
            1,
            Seconds::from_integer(0),
            Seconds::from_integer(2),
        )),
        transition_segment(
            2,
            1,
            clip_side(1, 2, 4, Vec::new()),
            TransitionSource::Black,
        ),
    ]);
    let err = p.invariants().expect_err("rate mismatch must fail");
    assert!(err.to_string().contains("rate does not match"), "{err}");

    // Transition contiguity mismatch (rate still equals the clip speed).
    let p = project_with_base_segments(vec![
        Segment::Clip(Clip::new(
            1,
            1,
            Seconds::from_integer(0),
            Seconds::from_integer(2),
        )),
        transition_segment(
            2,
            1,
            clip_side(1, 1, 2, Vec::new()),
            TransitionSource::Black,
        ),
    ]);
    let err = p.invariants().expect_err("non-contiguous side must fail");
    assert!(err.to_string().contains("not contiguous"), "{err}");

    // Black side beside a clip.
    let p = project_with_base_segments(vec![
        Segment::Clip(Clip::new(
            1,
            1,
            Seconds::from_integer(0),
            Seconds::from_integer(2),
        )),
        transition_segment(
            2,
            1,
            TransitionSource::Black,
            clip_side(1, 1, 2, Vec::new()),
        ),
        Segment::Clip(Clip::new(
            3,
            1,
            Seconds::from_integer(0),
            Seconds::from_integer(2),
        )),
    ]);
    let err = p.invariants().expect_err("black beside clip must fail");
    assert!(err.to_string().contains("black beside clip"), "{err}");

    // Clip side with no matching clip anywhere on the track.
    let p = project_with_base_segments(vec![
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        transition_segment(
            2,
            1,
            clip_side(1, 0, 1, Vec::new()),
            clip_side(1, 1, 2, Vec::new()),
        ),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
    ]);
    let err = p.invariants().expect_err("orphaned clip side must fail");
    assert!(err.to_string().contains("no matching clip"), "{err}");

    // Transition side effects mismatch.
    let p = project_with_base_segments(vec![
        Segment::Clip(Clip::new(
            1,
            1,
            Seconds::from_integer(0),
            Seconds::from_integer(2),
        )),
        transition_segment(
            2,
            1,
            clip_side(1, 2, 3, vec![Effect::eq(0.1, 1.0, 1.0)]),
            TransitionSource::Black,
        ),
    ]);
    let err = p.invariants().expect_err("effects mismatch must fail");
    assert!(err.to_string().contains("does not match clip"), "{err}");

    // Playhead outside its sequence.
    let mut p = seeded_document().project().clone();
    p.active_sequence_mut().playhead = Seconds::from_integer(99);
    let err = p.invariants().expect_err("playhead bound must fail");
    assert!(err.to_string().contains("playhead"), "{err}");
}

#[test]
fn transition_clip_side_between_gaps_is_not_satisfied_by_distant_clip() {
    let p = project_with_base_segments(vec![
        Segment::Clip(Clip::new(
            1,
            1,
            Seconds::from_integer(0),
            Seconds::from_integer(2),
        )),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        transition_segment(
            2,
            1,
            clip_side(1, 2, 3, Vec::new()),
            clip_side(1, 3, 4, Vec::new()),
        ),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        Segment::Clip(Clip::new(
            3,
            1,
            Seconds::from_integer(0),
            Seconds::from_integer(2),
        )),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        Segment::Clip(Clip::new(
            4,
            1,
            Seconds::from_integer(4),
            Seconds::from_integer(5),
        )),
    ]);
    let err = p
        .invariants()
        .expect_err("both sides between gaps must fail");
    assert!(err.to_string().contains("no matching clip"), "{err}");
}

#[test]
fn transition_side_across_gap_checks_effects() {
    let effect = |amount| Effect::eq(amount, 1.0, 1.0);
    // Outgoing clip side crosses a gap before the transition; the immediate
    // incoming side still touches its own clip, so only the distant-clip check
    // can catch the stale effects.
    let outgoing = project_with_base_segments(vec![
        Segment::Clip(Clip::new(
            1,
            1,
            Seconds::from_integer(0),
            Seconds::from_integer(2),
        )),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        transition_segment(
            2,
            1,
            clip_side(1, 2, 3, vec![effect(0.2)]),
            clip_side(1, 3, 4, vec![effect(0.3)]),
        ),
        Segment::Clip(Clip {
            effects: vec![effect(0.3)],
            ..Clip::new(3, 1, Seconds::from_integer(3), Seconds::from_integer(4))
        }),
    ]);
    let err = outgoing
        .invariants()
        .expect_err("outgoing cross-gap effects mismatch must fail");
    assert!(err.to_string().contains("no matching clip"), "{err}");

    // Incoming clip side crosses a gap after the transition; the immediate
    // outgoing side still touches its clip.
    let incoming = project_with_base_segments(vec![
        Segment::Clip(Clip {
            effects: vec![effect(0.2)],
            ..Clip::new(1, 1, Seconds::from_integer(0), Seconds::from_integer(1))
        }),
        transition_segment(
            2,
            1,
            clip_side(1, 1, 2, vec![effect(0.2)]),
            clip_side(1, 2, 3, vec![effect(0.3)]),
        ),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        Segment::Clip(Clip {
            effects: vec![effect(0.4)],
            ..Clip::new(3, 1, Seconds::from_integer(3), Seconds::from_integer(5))
        }),
    ]);
    let err = incoming
        .invariants()
        .expect_err("incoming cross-gap effects mismatch must fail");
    assert!(err.to_string().contains("no matching clip"), "{err}");
}

#[test]
fn transition_side_with_keyed_effect_still_checks_static_effects() {
    use crate::timeline::{CropKey, Ease};
    let keyed = || Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 50.0,
        h: 50.0,
        keys: vec![CropKey::of(
            Seconds::from_integer(1),
            0.0,
            0.0,
            50.0,
            50.0,
            Ease::Linear,
        )],
        origin: Seconds::from_integer(0),
    };
    let clip = Clip {
        effects: vec![keyed(), Effect::eq(0.1, 1.0, 1.0)],
        ..Clip::new(1, 1, Seconds::from_integer(0), Seconds::from_integer(2))
    };
    let p = project_with_base_segments(vec![
        Segment::Clip(clip),
        transition_segment(
            2,
            1,
            clip_side(1, 2, 3, vec![keyed(), Effect::eq(0.2, 1.0, 1.0)]),
            TransitionSource::Black,
        ),
    ]);
    let err = p.invariants().expect_err("static effect drift must fail");
    assert!(err.to_string().contains("does not match clip"), "{err}");
}

#[test]
#[should_panic(expected = "model invariants after apply")]
fn deferred_annotations_do_not_skip_edit_invariants() {
    let doc = seeded_document();
    let mut project = doc.project().clone();
    let mut history = History::default();
    history.set_defer_annotations(true);
    let batch = Batch {
        ops: vec![EditOp::Insert {
            track: 0,
            index: 1,
            segment: Segment::Gap(Gap {
                duration: Seconds::from_integer(1),
            }),
        }],
        desc: "adjacent gaps under a deferred batch".into(),
        ..Batch::default()
    };
    let _ = history.apply(&mut project, batch, 0);
}

fn contiguous_pair_document() -> Document {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(crate::project::VideoSettings {
        width: 320,
        height: 240,
    });
    let a = p.add_asset("/media/a.mp4".into(), probe("10")).unwrap().0;
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip::new(
            1,
            a,
            Seconds::from_integer(0),
            Seconds::from_integer(2),
        )),
        Segment::Clip(Clip::new(
            2,
            a,
            Seconds::from_integer(2),
            Seconds::from_integer(4),
        )),
    ];
    Document::new(p)
}

#[test]
fn clip_clip_transition_and_retime_preserve_invariants() {
    let mut doc = contiguous_pair_document();
    let mut reg = None;
    let out = doc
        .edit(
            &Action::Transition {
                track: 0,
                at: 2.0,
                kind: Some(TransitionKind::Dissolve),
                len: Some(TransitionLen::Frames(30)),
            },
            0.0,
            &mut reg,
        )
        .unwrap();
    assert!(out.changed, "the clip↔clip seam accepts a dissolve");
    doc.invariants().expect("clip-clip transition invariants");
    let segments = &doc.project().timeline.video_track().unwrap().segments;
    let Segment::Transition(blend) = &segments[1] else {
        panic!("expected clip/transition/clip, got {segments:?}")
    };
    assert!(matches!(blend.a, TransitionSource::Clip { .. }));
    assert!(matches!(blend.b, TransitionSource::Clip { .. }));
    assert_eq!(blend.dur, Seconds::from_integer(1));

    let out = doc
        .edit(
            &Action::Transition {
                track: 0,
                at: 2.0,
                kind: Some(TransitionKind::Dissolve),
                len: Some(TransitionLen::Percent(200.0)),
            },
            0.0,
            &mut reg,
        )
        .unwrap();
    assert!(out.changed, "retime shrinks the blend and scales its sides");
    doc.invariants().expect("retimed transition invariants");
    doc.undo().unwrap();
    doc.invariants().expect("retime undo invariants");
}

#[test]
fn invariant_verifier_covers_required_edit_families() {
    // No-op speed edit leaves the timeline and playhead untouched.
    let mut doc = seeded_document();
    let mut reg = None;
    doc.set_playhead(1.0);
    let before = crate::testing::without_revision(doc.project());
    let playhead = doc.project().playhead;
    let out = doc
        .edit(
            &Action::SetSpeed {
                track: 0,
                clip: 1,
                rate: Seconds::from_integer(1),
            },
            0.0,
            &mut reg,
        )
        .unwrap();
    assert!(!out.changed, "same speed is a no-op");
    assert_eq!(
        doc.project().playhead,
        playhead,
        "no-op does not move playhead"
    );
    assert_eq!(crate::testing::without_revision(doc.project()), before);
    doc.invariants().expect("no-op invariants");

    // Explicit seek clamps to last_frame and the verifier sees the cursor in bounds.
    let landed = doc.set_playhead(99.0);
    assert!(landed <= crate::time::secs_f64(&doc.project().last_frame()));
    doc.invariants().expect("playhead clamp invariants");

    // Speed retime ripples, keeps duration = source / rate, and round-trips.
    let mut doc = seeded_document();
    let end_before = doc.project().timeline.end();
    let before = crate::testing::without_revision(doc.project());
    let out = doc
        .edit(
            &Action::SetSpeed {
                track: 0,
                clip: 1,
                rate: Seconds::from_integer(2),
            },
            0.0,
            &mut reg,
        )
        .unwrap();
    assert!(out.changed);
    let retimed = match &doc.project().timeline.track(0).unwrap().segments[0] {
        Segment::Clip(c) => c.clone(),
        other => panic!("expected clip #1, got {other:?}"),
    };
    assert_eq!(retimed.speed, Seconds::from_integer(2));
    assert_eq!(
        retimed.duration(),
        retimed.source_duration() / retimed.speed,
        "timeline duration is source / speed"
    );
    assert_eq!(
        doc.project().timeline.end(),
        end_before - Seconds::from_integer(1)
    );
    doc.invariants().expect("speed retime invariants");
    doc.undo().unwrap();
    assert_eq!(crate::testing::without_revision(doc.project()), before);
    doc.invariants().expect("speed undo invariants");

    // Base-track gap ripple shifts synced overlay/audio tracks by the same span.
    let mut doc = seeded_document();
    let base_end = doc.project().timeline.track(0).unwrap().end();
    let overlay_end = doc.project().timeline.track(1).unwrap().end();
    let audio_end = doc.project().timeline.track(2).unwrap().end();
    let out = doc
        .edit(
            &Action::InsertGap {
                track: 0,
                at: 1.0,
                len: GapLen::Frames(6),
            },
            0.0,
            &mut reg,
        )
        .unwrap();
    assert!(out.changed);
    let delta = Seconds::new(6, 30);
    assert_eq!(
        doc.project().timeline.track(0).unwrap().end(),
        base_end + delta
    );
    assert_eq!(
        doc.project().timeline.track(1).unwrap().end(),
        overlay_end + delta
    );
    assert_eq!(
        doc.project().timeline.track(2).unwrap().end(),
        audio_end + delta
    );
    for ti in [1, 2] {
        let segments = &doc.project().timeline.track(ti).unwrap().segments;
        assert!(
            segments
                .iter()
                .any(|s| matches!(s, Segment::Gap(g) if g.duration == delta)),
            "track {ti} received the same gap span: {segments:?}"
        );
    }
    doc.invariants().expect("gap ripple invariants");

    // A non-base sync-off track opts out of the base ripple; synced audio shifts.
    let mut doc = seeded_document();
    doc.project
        .active_sequence_mut()
        .timeline
        .track_mut(2)
        .unwrap()
        .sync = false;
    let audio_before = doc.project().timeline.track(2).unwrap().segments.clone();
    let overlay_end = doc.project().timeline.track(1).unwrap().end();
    doc.edit(
        &Action::InsertGap {
            track: 0,
            at: 1.0,
            len: GapLen::Frames(6),
        },
        0.0,
        &mut reg,
    )
    .unwrap();
    assert_eq!(
        doc.project().timeline.track(1).unwrap().end(),
        overlay_end + Seconds::new(6, 30)
    );
    assert_eq!(
        doc.project().timeline.track(2).unwrap().segments,
        audio_before,
        "sync off leaves the track local"
    );
    doc.invariants().expect("sync off invariants");

    // Transition add/undo keeps side continuity and rates valid.
    let mut doc = seeded_document();
    let out = doc
        .edit(
            &Action::Transition {
                track: 0,
                at: 2.0,
                kind: Some(TransitionKind::Dissolve),
                len: Some(TransitionLen::Frames(6)),
            },
            0.0,
            &mut reg,
        )
        .unwrap();
    assert!(out.changed);
    doc.invariants().expect("transition invariants");
    doc.undo().unwrap();
    doc.invariants().expect("transition undo invariants");

    // Overlay edit stays local to its track; base and audio are unchanged.
    let mut doc = seeded_document();
    let base_before = doc.project().timeline.track(0).unwrap().segments.clone();
    let audio_before = doc.project().timeline.track(2).unwrap().segments.clone();
    let overlay_end = doc.project().timeline.track(1).unwrap().end();
    let out = doc
        .edit(
            &Action::InsertGap {
                track: 1,
                at: 1.0,
                len: GapLen::Frames(3),
            },
            0.0,
            &mut reg,
        )
        .unwrap();
    assert!(out.changed);
    assert_eq!(
        doc.project().timeline.track(0).unwrap().segments,
        base_before
    );
    assert_eq!(
        doc.project().timeline.track(2).unwrap().segments,
        audio_before
    );
    assert_eq!(
        doc.project().timeline.track(1).unwrap().end(),
        overlay_end + Seconds::new(3, 30)
    );
    doc.invariants().expect("overlay local invariants");

    // Range Lift replaces clip #1 with a gap, folds the trailing gap, keeps the
    // timeline length and leaves the playhead offset in place.
    let mut doc = seeded_document();
    doc.set_playhead(0.5);
    let playhead_before = doc.project().playhead;
    let end = doc.project().timeline.end();
    let out = doc
        .edit(
            &Action::DeleteRange {
                track: 0,
                start: 0,
                end: 0,
                ripple: false,
            },
            0.0,
            &mut reg,
        )
        .unwrap();
    assert!(out.changed);
    assert_eq!(doc.project().timeline.end(), end);
    assert_eq!(doc.project().playhead, playhead_before);
    let segments = &doc.project().timeline.track(0).unwrap().segments;
    assert!(
        matches!(
            segments.as_slice(),
            [Segment::Gap(g), Segment::Clip(c)]
                if g.duration == Seconds::new(5, 2) && c.id == 2
        ),
        "lift leaves one folded gap then clip #2: {segments:?}"
    );
    doc.invariants().expect("range lift invariants");
}
