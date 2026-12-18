//! Model invariant verifier and deterministic seeded edit-sequence tests.

use super::*;
use crate::action::{Action, Edge, GapLen, Register, Target, TextLen, TransitionLen};
use crate::time::{Seconds, checked_frames_to_seconds};
use crate::timeline::{Gap, TransitionKind, TransitionSource};

fn seeded_document() -> Document {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(crate::project::VideoSettings {
        width: 320,
        height: 240,
    });
    let a = p
        .add_asset("/media/a.mp4".into(), probe("10"))
        .expect("asset a")
        .0;
    let b = p
        .add_asset("/media/b.mp4".into(), probe("10"))
        .expect("asset b")
        .0;
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip::new(
            1,
            a,
            Seconds::from_integer(0),
            Seconds::from_integer(2),
        )),
        Segment::Gap(Gap {
            duration: Seconds::new(1, 2),
        }),
        Segment::Clip(Clip::new(
            2,
            b,
            Seconds::from_integer(1),
            Seconds::from_integer(4),
        )),
    ];
    let overlay = p.timeline.add_track(crate::timeline::TrackKind::Video);
    p.timeline.track_mut(overlay).unwrap().segments = vec![Segment::Clip(Clip::new(
        3,
        a,
        Seconds::from_integer(1),
        Seconds::from_integer(3),
    ))];
    let c = p
        .add_asset(
            "/media/c.wav".into(),
            crate::testing::Probe::new().duration("10").audio().build(),
        )
        .expect("asset c")
        .0;
    let audio = p.timeline.add_track(crate::timeline::TrackKind::Audio);
    p.timeline.track_mut(audio).unwrap().segments = vec![Segment::Clip(Clip::new(
        4,
        c,
        Seconds::from_integer(0),
        Seconds::from_integer(2),
    ))];
    Document::new(p)
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 17
    }

    fn pick(&mut self, n: usize) -> usize {
        (self.next() as usize) % n.max(1)
    }

    fn bool(&mut self) -> bool {
        self.next() & 1 == 0
    }
}

fn fps_secs(project: &Project, frames: i64) -> f64 {
    let fps = project.fps.unwrap_or_else(|| Seconds::from_integer(30));
    crate::time::secs_f64(&(Seconds::from_integer(frames) / fps))
}

fn random_action(project: &Project, rng: &mut Rng) -> Action {
    let fps = project.fps.unwrap_or_else(|| Seconds::from_integer(30));
    let end_frames = (crate::time::secs_f64(&project.timeline.end()) * crate::time::secs_f64(&fps))
        .max(1.0) as i64;
    let at_frames = (rng.next() % end_frames.max(1) as u64) as i64;
    let at = fps_secs(project, at_frames);
    let at2 = fps_secs(project, (rng.next() % end_frames.max(1) as u64) as i64);
    let track_count = project.timeline.tracks.len();
    let track = if track_count > 1 && rng.pick(5) == 0 {
        1 + rng.pick(track_count - 1)
    } else {
        0
    };
    let audio_track = project
        .timeline
        .tracks
        .iter()
        .position(|t| t.kind == crate::timeline::TrackKind::Audio);
    let clip_ids: Vec<u32> = project
        .timeline
        .tracks
        .iter()
        .flat_map(|t| &t.segments)
        .filter_map(|s| match s {
            Segment::Clip(c) => Some(c.id),
            _ => None,
        })
        .collect();
    let clip = clip_ids
        .get(rng.pick(clip_ids.len().max(1)))
        .copied()
        .unwrap_or(1);
    let asset = project.media.first().map(|a| a.id).unwrap_or(1);
    let frames = (rng.pick(12) + 1) as i64;
    match rng.pick(15) {
        0 => Action::Split { track: 0, at },
        1 => Action::SplitAll { at },
        2 => Action::InsertGap {
            track,
            at,
            len: GapLen::Frames(frames),
        },
        3 => Action::Delete {
            track,
            target: Target::At(at),
            ripple: rng.bool(),
        },
        4 => Action::Paste {
            track: if project
                .timeline
                .track(track)
                .is_some_and(|t| t.kind == crate::timeline::TrackKind::Video)
            {
                track
            } else {
                0
            },
            at,
            ripple: rng.bool(),
            segment: Some(Segment::Clip(Clip::new(
                0,
                asset,
                Seconds::from_integer(0),
                Seconds::from_integer(1),
            ))),
        },
        5 => Action::SetSpeed {
            track: if project.timeline.track(track).is_some() {
                track
            } else {
                0
            },
            clip,
            rate: if rng.bool() {
                Seconds::new(1, 2)
            } else {
                Seconds::from_integer(2)
            },
        },
        6 => Action::Transition {
            track: 0,
            at,
            kind: if rng.bool() {
                TransitionKind::Dissolve
            } else {
                TransitionKind::FadeBlack
            },
            len: TransitionLen::Frames((rng.pick(14) + 2) as i64),
        },
        7 => Action::TrimIn {
            track: 0,
            at,
            ripple: rng.bool(),
            target: None,
        },
        8 => Action::TrimOut {
            track: 0,
            at,
            ripple: rng.bool(),
            target: None,
        },
        9 => Action::Extend {
            track: 0,
            target: Target::At(at),
            edge: if rng.bool() { Edge::In } else { Edge::Out },
            to: at2,
            ripple: rng.bool(),
        },
        10 => {
            let len = project
                .timeline
                .track(track)
                .map_or(0, |t| t.segments.len());
            if len < 2 {
                Action::Split { track: 0, at }
            } else {
                let a = rng.pick(len);
                let b = rng.pick(len);
                Action::DeleteRange {
                    track,
                    start: a.min(b),
                    end: a.max(b),
                    ripple: rng.bool(),
                }
            }
        }
        11 => {
            if track_count > 1 && rng.bool() {
                let sync = rng.bool();
                Action::TrackSync {
                    track: 1 + rng.pick(track_count - 1),
                    sync,
                }
            } else {
                Action::TrackMute {
                    track: rng.pick(track_count),
                }
            }
        }
        12 => Action::AddText {
            track: 0,
            at,
            len: TextLen::Frames(frames),
            text: "title".into(),
            style: crate::timeline::TextStyle::default(),
        },
        13 => Action::AddEffect {
            track: if project
                .timeline
                .track(track)
                .is_some_and(|t| t.kind == crate::timeline::TrackKind::Video)
            {
                track
            } else {
                0
            },
            clip,
            effect: crate::timeline::Effect::eq(0.1, 1.0, 1.0),
            index: None,
        },
        _ => {
            if let Some(ai) = audio_track {
                Action::InsertGap {
                    track: ai,
                    at,
                    len: GapLen::Frames(frames),
                }
            } else {
                Action::PurgeStumps { track: Some(track) }
            }
        }
    }
}

#[test]
fn deterministic_seeded_edits_preserve_invariants_and_undo_redo() {
    let seeds = [1u64, 7, 42, 0x2026_1217, 0xDEAD_BEEF];
    for seed in seeds {
        let mut doc = seeded_document();
        let mut rng = Rng(seed);
        let mut register: Option<Register> = None;
        let mut log: Vec<String> = Vec::new();
        let mut successes = 0usize;
        for step in 0..120 {
            let action = random_action(doc.project(), &mut rng);
            log.push(format!("{step}: {action:?}"));
            let before_playhead = doc.project().playhead;
            let before = crate::testing::without_revision(doc.project());
            let fps = doc
                .project()
                .fps
                .unwrap_or_else(|| Seconds::from_integer(30));
            let from = fps_secs(doc.project(), (rng.next() % 20) as i64);
            let outcome = match doc.edit(&action, from, &mut register) {
                Ok(outcome) => outcome,
                Err(_) => continue,
            };
            successes += 1;
            if let Some(frame) = outcome.playhead {
                doc.set_playhead(crate::time::secs_f64(
                    &checked_frames_to_seconds(frame, fps).unwrap_or(Seconds::from_integer(0)),
                ));
            } else {
                // A front-end persists the cursor after every edit, clamping a
                // shortened timeline's stale playhead.
                let stale = doc.project().playhead;
                doc.set_playhead(crate::time::secs_f64(&stale));
            }
            if let Err(error) = doc.invariants() {
                panic!(
                    "seed {seed} step {step}: {error}\naction: {action:?}\nlog:\n{}",
                    log.join("\n")
                );
            }
            if outcome.changed {
                let after = crate::testing::without_revision(doc.project());
                let after_playhead = doc.project().playhead;
                doc.undo().expect("undo changed action");
                doc.project.active_sequence_mut().playhead = before_playhead;
                if let Err(error) = doc.invariants() {
                    panic!(
                        "seed {seed} step {step} after undo: {error}\naction: {action:?}\nlog:\n{}",
                        log.join("\n")
                    );
                }
                assert_eq!(
                    crate::testing::without_revision(doc.project()),
                    before,
                    "seed {seed} step {step} undo mismatch\naction: {action:?}\nlog:\n{}",
                    log.join("\n")
                );
                doc.redo().expect("redo changed action");
                doc.project.active_sequence_mut().playhead = after_playhead;
                if let Err(error) = doc.invariants() {
                    panic!(
                        "seed {seed} step {step} after redo: {error}\naction: {action:?}\nlog:\n{}",
                        log.join("\n")
                    );
                }
                assert_eq!(
                    crate::testing::without_revision(doc.project()),
                    after,
                    "seed {seed} step {step} redo mismatch\naction: {action:?}\nlog:\n{}",
                    log.join("\n")
                );
            }
        }
        assert!(
            successes >= 20,
            "seed {seed}: too few valid edits ({successes})"
        );
    }
}

#[test]
fn verifier_rejects_seeded_violations() {
    let mut p = seeded_document().project().clone();
    // Out-of-media clip.
    let clip = p.timeline.video_track_mut().unwrap().segments[0].clone();
    if let Segment::Clip(mut c) = clip {
        c.asset_out = Seconds::from_integer(99);
        p.timeline.video_track_mut().unwrap().segments[0] = Segment::Clip(c);
    }
    let err = p.invariants().expect_err("clip past EOF must fail");
    assert!(err.to_string().contains("media bounds"), "{err}");

    // Adjacent gaps.
    let mut p = seeded_document().project().clone();
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
    ];
    let err = p.invariants().expect_err("adjacent gaps must fail");
    assert!(err.to_string().contains("adjacent gaps"), "{err}");

    // Transition side continuity/rate.
    let mut p = seeded_document().project().clone();
    let asset = p.media[0].id;
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip::new(
            1,
            asset,
            Seconds::from_integer(0),
            Seconds::from_integer(2),
        )),
        Segment::Transition(crate::timeline::Transition {
            id: 2,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Clip {
                asset,
                src_in: Seconds::from_integer(2),
                src_out: Seconds::from_integer(4),
                effects: Vec::new(),
            },
            b: TransitionSource::Black,
        }),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
    ];
    let err = p
        .invariants()
        .expect_err("mismatched transition rate must fail");
    assert!(err.to_string().contains("rate does not match"), "{err}");

    // Playhead outside its sequence.
    let mut p = seeded_document().project().clone();
    p.active_sequence_mut().playhead = Seconds::from_integer(99);
    let err = p.invariants().expect_err("playhead bound must fail");
    assert!(err.to_string().contains("playhead"), "{err}");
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

    // Speed retime ripples and round-trips through undo.
    let mut doc = seeded_document();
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
    doc.invariants().expect("speed retime invariants");
    doc.undo().unwrap();
    assert_eq!(crate::testing::without_revision(doc.project()), before);
    doc.invariants().expect("speed undo invariants");

    // Base-track gap ripple shifts synced overlay/audio tracks.
    let mut doc = seeded_document();
    let overlay = doc.project().timeline.tracks[1].clone();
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
    assert_ne!(
        doc.project().timeline.tracks[1].segments,
        overlay.segments,
        "synced overlay track ripples with the base"
    );
    doc.invariants().expect("gap ripple invariants");

    // Transition add/undo keeps side continuity and rates valid.
    let mut doc = seeded_document();
    let out = doc
        .edit(
            &Action::Transition {
                track: 0,
                at: 2.0,
                kind: TransitionKind::Dissolve,
                len: TransitionLen::Frames(6),
            },
            0.0,
            &mut reg,
        )
        .unwrap();
    assert!(out.changed);
    doc.invariants().expect("transition invariants");
    doc.undo().unwrap();
    doc.invariants().expect("transition undo invariants");

    // Overlay edit stays local to its track.
    let mut doc = seeded_document();
    let base_end = doc.project().timeline.track(0).unwrap().end();
    doc.edit(
        &Action::InsertGap {
            track: 1,
            at: 1.0,
            len: GapLen::Frames(3),
        },
        0.0,
        &mut reg,
    )
    .unwrap();
    assert_eq!(doc.project().timeline.track(0).unwrap().end(), base_end);
    doc.invariants().expect("overlay local invariants");

    // Range Lift leaves a gap and keeps timeline length.
    let mut doc = seeded_document();
    let end = doc.project().timeline.end();
    doc.edit(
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
    assert_eq!(doc.project().timeline.end(), end);
    doc.invariants().expect("range lift invariants");
}
