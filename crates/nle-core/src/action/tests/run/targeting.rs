//! Positional targeting: an `--at` near a cut must name the segment the raw
//! position sits in, not the one its frame snap rounds to.

use super::*;

/// [Clip #7 0..2] [Clip #9 2..4], 30 fps, same source, ids offset from the
/// indices so an id-vs-index mix-up cannot pass.
fn cut_fixture() -> Project {
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let a = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset")
        .0;
    p.timeline.video_track_mut().unwrap().segments = vec![
        crate::testing::clip(7, a, 0, 2),
        crate::testing::clip(9, a, 0, 2),
    ];
    p
}

/// `(start, duration)` of a clip by id, in timeline frames' worth of seconds.
fn clip_span(p: &Project, id: u32) -> Option<(Seconds, Seconds)> {
    let mut acc = Seconds::from_integer(0);
    for segment in &p.timeline.video_track().unwrap().segments {
        if let Segment::Clip(c) = segment
            && c.id == id
        {
            return Some((acc, c.duration()));
        }
        acc += segment.duration();
    }
    None
}

fn span(start: Seconds, duration: Seconds) -> Option<(Seconds, Seconds)> {
    Some((start, duration))
}

// The four `--at` values used below bracket frame 60 (2.0 s at 30 fps): two
// below the rounding boundary, the cut itself, and one just above it.

fn trim_out(p: &mut Project, at: f64) {
    run(
        p,
        &mut None,
        &Action::TrimOut {
            track: 0,
            at,
            ripple: false,
            target: None,
        },
    )
    .expect("a trim near a cut");
}

fn trim_in(p: &mut Project, at: f64) {
    run(
        p,
        &mut None,
        &Action::TrimIn {
            track: 0,
            at,
            ripple: false,
            target: None,
        },
    )
    .expect("a trim near a cut");
}

#[test]
fn trim_out_below_a_cut_trims_the_left_clip_only() {
    for at in [1.9833, 1.9834] {
        let mut p = cut_fixture();
        trim_out(&mut p, at);
        assert_eq!(
            clip_span(&p, 9),
            span(Seconds::from_integer(2), Seconds::from_integer(2)),
            "#9 is untouched at {at}"
        );
        assert_eq!(
            clip_span(&p, 7),
            span(Seconds::from_integer(0), Seconds::new(59, 30)),
            "#7 gave up exactly one frame at {at}"
        );
    }
}

#[test]
fn trim_out_on_a_cut_targets_the_clip_starting_there() {
    // The exact boundary keeps its long-standing side choice (`o` addresses
    // the segment starting at the cut) but clamps the clip to one frame
    // instead of deleting it.
    let mut p = cut_fixture();
    trim_out(&mut p, 2.0);
    assert_eq!(
        clip_span(&p, 7),
        span(Seconds::from_integer(0), Seconds::from_integer(2)),
        "the left clip is untouched"
    );
    assert_eq!(
        clip_span(&p, 9),
        span(Seconds::from_integer(2), Seconds::new(1, 30)),
        "the right clip was addressed and keeps its first frame"
    );
}

#[test]
fn trim_out_above_a_cut_trims_the_right_clip_only() {
    let mut p = cut_fixture();
    trim_out(&mut p, 2.0166);
    assert_eq!(
        clip_span(&p, 7),
        span(Seconds::from_integer(0), Seconds::from_integer(2)),
        "#7 is untouched"
    );
    assert_eq!(
        clip_span(&p, 9),
        span(Seconds::from_integer(2), Seconds::new(1, 30)),
        "#9 keeps its first frame"
    );
}

#[test]
fn trim_in_below_a_cut_trims_the_left_clip_only() {
    for at in [1.9833, 1.9834] {
        let mut p = cut_fixture();
        trim_in(&mut p, at);
        assert_eq!(
            clip_span(&p, 9),
            span(Seconds::from_integer(2), Seconds::from_integer(2)),
            "#9 is untouched at {at}"
        );
        assert_eq!(
            clip_span(&p, 7),
            span(Seconds::new(59, 30), Seconds::new(1, 30)),
            "#7 keeps only its last frame at {at}"
        );
    }
}

#[test]
fn trim_in_on_a_cut_targets_the_clip_ending_there() {
    let mut p = cut_fixture();
    trim_in(&mut p, 2.0);
    assert_eq!(
        clip_span(&p, 7),
        span(Seconds::new(59, 30), Seconds::new(1, 30)),
        "the left clip was addressed and keeps its last frame"
    );
    assert_eq!(
        clip_span(&p, 9),
        span(Seconds::from_integer(2), Seconds::from_integer(2)),
        "the right clip is untouched"
    );
}

#[test]
fn trim_in_above_a_cut_trims_the_right_clip_only() {
    let mut p = cut_fixture();
    trim_in(&mut p, 2.0166);
    assert_eq!(
        clip_span(&p, 7),
        span(Seconds::from_integer(0), Seconds::from_integer(2)),
        "#7 is untouched"
    );
    assert_eq!(
        clip_span(&p, 9),
        span(Seconds::new(61, 30), Seconds::new(59, 30)),
        "#9 lost exactly its first frame"
    );
}

#[test]
fn delete_at_targets_the_side_the_raw_position_is_on() {
    for (at, gone, kept) in [(1.9833, 7, 9), (1.9834, 7, 9), (2.0, 9, 7), (2.0166, 9, 7)] {
        let mut p = cut_fixture();
        run(
            &mut p,
            &mut None,
            &Action::Delete {
                track: 0,
                target: Target::At(at),
                ripple: false,
            },
        )
        .expect("delete near a cut");
        assert_eq!(clip_span(&p, gone), None, "#{gone} is deleted at {at}");
        assert!(clip_span(&p, kept).is_some(), "#{kept} survives at {at}");
    }
}

#[test]
fn yank_at_targets_the_side_the_raw_position_is_on() {
    for (at, expected) in [(1.9833, 7), (1.9834, 7), (2.0, 9), (2.0166, 9)] {
        let mut p = cut_fixture();
        let mut reg = None;
        run(
            &mut p,
            &mut reg,
            &Action::Yank {
                track: 0,
                target: Target::At(at),
            },
        )
        .expect("yank near a cut");
        assert!(
            matches!(
                reg,
                Some(Register { ref entries })
                    if matches!(
                        entries.as_slice(),
                        [RegisterEntry { segment: Segment::Clip(Clip { id, .. }), .. }] if *id == expected
                    )
            ),
            "yank at {at} addressed #{expected}: {reg:?}"
        );
    }
}

#[test]
fn trim_clip_target_must_contain_the_edge() {
    // The edge names the new position; `--clip` names its owner. The two must
    // agree, so a stale id or a moved edge refuses instead of retargeting.
    let mut p = cut_fixture();
    run(
        &mut p,
        &mut None,
        &Action::TrimOut {
            track: 0,
            at: 2.5,
            ripple: false,
            target: Some(TrimTarget::Clip(9)),
        },
    )
    .expect("clip #9 contains 2.5");
    assert_eq!(
        clip_span(&p, 9),
        span(Seconds::from_integer(2), Seconds::new(1, 2)),
        "the named clip is the target"
    );
    assert_eq!(
        clip_span(&p, 7),
        span(Seconds::from_integer(0), Seconds::from_integer(2)),
        "the neighbour is untouched"
    );

    let mut p = cut_fixture();
    let err = run(
        &mut p,
        &mut None,
        &Action::TrimOut {
            track: 0,
            at: 2.5,
            ripple: false,
            target: Some(TrimTarget::Clip(7)),
        },
    )
    .expect_err("2.5 is outside clip #7");
    assert!(err.to_string().contains("outside clip #7"), "{err}");

    let mut p = cut_fixture();
    assert!(matches!(
        run(
            &mut p,
            &mut None,
            &Action::TrimIn {
                track: 0,
                at: 1.0,
                ripple: false,
                target: Some(TrimTarget::Clip(99)),
            },
        ),
        Err(EditError::ClipNotFound(99))
    ));
}

#[test]
fn trim_segment_target_addresses_the_index_and_refuses_a_bad_one() {
    let mut p = cut_fixture();
    run(
        &mut p,
        &mut None,
        &Action::TrimOut {
            track: 0,
            at: 2.5,
            ripple: false,
            target: Some(TrimTarget::Segment(1)),
        },
    )
    .expect("segment 1 is clip #9");
    assert_eq!(
        clip_span(&p, 9),
        span(Seconds::from_integer(2), Seconds::new(1, 2)),
        "the indexed segment is the target"
    );

    assert!(matches!(
        run(
            &mut cut_fixture(),
            &mut None,
            &Action::TrimOut {
                track: 0,
                at: 1.0,
                ripple: false,
                target: Some(TrimTarget::Segment(9)),
            },
        ),
        Err(EditError::SegmentNotFound(9))
    ));
}

#[test]
fn trim_segment_target_can_address_a_gap() {
    // [Clip #7 0..2] [Gap 1 @2..3] [Clip #9 3..5]
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let a = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset")
        .0;
    p.timeline.video_track_mut().unwrap().segments = vec![
        crate::testing::clip(7, a, 0, 2),
        crate::testing::gap(1),
        crate::testing::clip(9, a, 0, 2),
    ];
    run(
        &mut p,
        &mut None,
        &Action::TrimIn {
            track: 0,
            at: 2.5,
            ripple: false,
            target: Some(TrimTarget::Segment(1)),
        },
    )
    .expect("segment 1 is the gap");
    assert_eq!(
        clip_span(&p, 9),
        span(Seconds::new(5, 2), Seconds::from_integer(2)),
        "the gap lost its front and the follower slid"
    );
}

#[test]
fn trim_clip_target_finds_the_clips_own_track() {
    let mut p = cut_fixture();
    let a = match &p.timeline.video_track().unwrap().segments[0] {
        Segment::Clip(c) => c.asset,
        other => panic!("expected the base clip, got {other:?}"),
    };
    let ti = p.timeline.add_track(crate::timeline::TrackKind::Video);
    p.timeline.track_mut(ti).unwrap().segments = vec![crate::testing::clip(21, a, 0, 2)];
    // `--track 0` points at the base track, but clip ids are unique across
    // tracks: `--clip 21` must find the overlay.
    run(
        &mut p,
        &mut None,
        &Action::TrimOut {
            track: 0,
            at: 1.0,
            ripple: false,
            target: Some(TrimTarget::Clip(21)),
        },
    )
    .expect("clip #21 is on the overlay");
    assert_eq!(
        p.timeline.track(ti).unwrap().segments[0].duration(),
        Seconds::from_integer(1),
        "the overlay clip was trimmed"
    );
    assert_eq!(
        clip_span(&p, 7),
        span(Seconds::from_integer(0), Seconds::from_integer(2)),
        "the base track is untouched"
    );
}

#[test]
fn a_trim_outside_the_timeline_says_no_segment() {
    // A 2 s timeline: a position past it (or negative) has no segment to
    // trim, which is a different refusal from "the edge is already there".
    let mut p = cut_fixture();
    p.timeline.video_track_mut().unwrap().segments.truncate(1);
    for (out, at) in [(true, 3.0), (false, 3.0), (true, -1.0), (false, -1.0)] {
        let action = if out {
            Action::TrimOut {
                track: 0,
                at,
                ripple: false,
                target: None,
            }
        } else {
            Action::TrimIn {
                track: 0,
                at,
                ripple: false,
                target: None,
            }
        };
        let err = run(&mut p, &mut None, &action).expect_err("outside the timeline");
        assert!(
            matches!(err, EditError::NoSegment),
            "out={out} at {at}: {err}"
        );
    }
    // A real edge still reports the edge, not a missing segment.
    let err = run(
        &mut p,
        &mut None,
        &Action::TrimIn {
            track: 0,
            at: 0.0,
            ripple: false,
            target: None,
        },
    )
    .expect_err("the start edge has nothing on its side");
    assert!(matches!(err, EditError::NothingToTrim(_)), "{err}");

    let mut empty = Project::new();
    empty.fps = Some(Seconds::new(30, 1));
    let err = run(
        &mut empty,
        &mut None,
        &Action::TrimOut {
            track: 0,
            at: 0.0,
            ripple: false,
            target: None,
        },
    )
    .expect_err("an empty timeline");
    assert!(matches!(err, EditError::NoSegment), "{err}");
}

#[test]
fn a_named_trim_refuses_to_consume_a_gap() {
    // [Clip #7 0..2] [Gap 1 @2..3] [Clip #9 3..5]. Consuming the gap would
    // shift every later `--seg`; the named form says "use delete" and leaves
    // the index (and the timeline) alone on a repeat.
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let a = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset")
        .0;
    p.timeline.video_track_mut().unwrap().segments = vec![
        crate::testing::clip(7, a, 0, 2),
        crate::testing::gap(1),
        crate::testing::clip(9, a, 0, 2),
    ];
    let trim = || Action::TrimIn {
        track: 0,
        at: 3.0,
        ripple: false,
        target: Some(TrimTarget::Segment(1)),
    };
    for _ in 0..2 {
        let err = run(&mut p, &mut None, &trim()).expect_err("a named gap trim");
        assert!(matches!(err, EditError::TrimWouldConsume { .. }), "{err}");
        assert!(err.to_string().contains("use delete"), "{err}");
    }
    assert!(
        matches!(
            &p.timeline.video_track().unwrap().segments[1],
            Segment::Gap(g) if g.duration == Seconds::from_integer(1)
        ),
        "the gap is still segment 1: {:?}",
        p.timeline.video_track().unwrap().segments
    );
    assert_eq!(
        clip_span(&p, 9),
        span(Seconds::from_integer(3), Seconds::from_integer(2)),
        "the following clip did not shift"
    );
}

#[test]
fn named_trim_on_adjacent_gap_region_does_not_delete_fragment() {
    // [Gap 1][Gap 1][Clip #7 2..4][Gap 1][Clip #9]: trimming the second
    // fragment as a named target would collapse the region and shift every
    // later `--seg`, so it must refuse without touching the track.
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let a = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset")
        .0;
    p.timeline.video_track_mut().unwrap().segments = vec![
        crate::testing::gap(1),
        crate::testing::gap(1),
        crate::testing::clip(7, a, 0, 2),
        crate::testing::gap(1),
        crate::testing::clip(9, a, 0, 2),
    ];
    let before = p.timeline.video_track().unwrap().segments.clone();
    for at in [1.0, 1.5] {
        let err = run(
            &mut p,
            &mut None,
            &Action::TrimOut {
                track: 0,
                at,
                ripple: false,
                target: Some(TrimTarget::Segment(1)),
            },
        )
        .expect_err("a named trim on a multi-fragment gap region");
        assert!(matches!(err, EditError::TrimWouldConsume { .. }), "{err}");
        assert_eq!(p.timeline.video_track().unwrap().segments, before);
    }
}

#[test]
fn a_repeated_trim_at_the_same_named_edge_refuses() {
    let mut p = cut_fixture();
    let trim = |p: &mut Project| {
        run(
            p,
            &mut None,
            &Action::TrimOut {
                track: 0,
                at: 1.0,
                ripple: false,
                target: Some(TrimTarget::Clip(7)),
            },
        )
    };
    trim(&mut p).expect("first trim");
    assert_eq!(
        clip_span(&p, 7),
        span(Seconds::from_integer(0), Seconds::from_integer(1)),
        "the clip is one second"
    );
    assert!(
        matches!(trim(&mut p), Err(EditError::NothingToTrim(_))),
        "the edge is already there"
    );
    assert_eq!(
        clip_span(&p, 7),
        span(Seconds::from_integer(0), Seconds::from_integer(1)),
        "the repeat did not delete or retarget the clip"
    );
}

#[test]
fn extend_at_arms_the_side_the_raw_position_is_on() {
    for (at, expected, to) in [
        (1.9833, 7, 0.5),
        (1.9834, 7, 0.5),
        (2.0, 9, 2.5),
        (2.0166, 9, 2.5),
    ] {
        let mut p = cut_fixture();
        run(
            &mut p,
            &mut None,
            &Action::Extend {
                track: 0,
                target: Target::At(at),
                edge: Edge::Out,
                to,
                ripple: false,
            },
        )
        .expect("extend near a cut");
        let (start, duration) = clip_span(&p, expected).expect("the addressed clip");
        assert_eq!(
            (start, duration),
            (
                if expected == 7 {
                    Seconds::from_integer(0)
                } else {
                    Seconds::from_integer(2)
                },
                Seconds::new(1, 2)
            ),
            "extend at {at} moved #{expected}'s tail"
        );
        let other = if expected == 7 { 9 } else { 7 };
        assert_eq!(
            clip_span(&p, other).map(|(_, d)| d),
            Some(Seconds::from_integer(2)),
            "#{other} is untouched at {at}"
        );
    }
}
