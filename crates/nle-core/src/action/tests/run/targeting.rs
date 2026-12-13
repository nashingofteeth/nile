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
