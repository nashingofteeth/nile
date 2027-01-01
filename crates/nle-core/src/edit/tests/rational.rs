use super::*;
use crate::time::Seconds;
use crate::timeline::{Transition, TransitionKind, TransitionSource};

#[test]
fn a_hostile_blend_side_refuses_trim_through_the_blend() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    let big = i64::MAX;
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip {
            id: 1,
            asset: a,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(2),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
        Segment::Transition(Transition {
            id: 3,
            dur: Seconds::from_integer(2),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Clip {
                asset: a,
                src_in: Seconds::new(1, big),
                src_out: Seconds::from_integer(1),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Black,
        }),
    ];
    let result = trim_at_on(&p, 0, 3.0, true, false);
    assert!(
        matches!(result, Err(EditError::TooLong(_))),
        "an overflowing trim side must be a typed refusal"
    );
}

#[test]
fn ensure_blend_fits_refuses_a_hostile_span_without_panicking() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("1"))
        .expect("asset");
    let big = i64::MAX;
    let blend = Transition {
        id: 5,
        dur: Seconds::from_integer(1),
        kind: TransitionKind::Dissolve,
        a: TransitionSource::Clip {
            asset: a,
            src_in: Seconds::new(1, big),
            src_out: Seconds::from_integer(big),
            effects: Vec::new(),
            owner: None,
        },
        b: TransitionSource::Black,
    };
    let result = crate::edit::transitions::ensure_blend_fits(&p, &blend);
    assert!(
        matches!(result, Err(EditError::BlendNoHandle { id: 5, .. })),
        "the out-of-bounds side must still be a typed refusal"
    );
}

#[test]
fn blend_edge_move_refuses_a_hostile_side_rate() {
    let big = 10_000_000_000_000_000i64;
    let blend = Transition {
        id: 1,
        dur: Seconds::new(1, big - 1),
        kind: TransitionKind::Dissolve,
        a: TransitionSource::Clip {
            asset: 1,
            src_in: Seconds::new(1, big),
            src_out: Seconds::new(big - 1, big),
            effects: Vec::new(),
            owner: None,
        },
        b: TransitionSource::Black,
    };
    let result = crate::edit::transitions::move_blend_edge(
        &blend,
        Seconds::from_integer(0),
        Seconds::new(1, 30),
        Seconds::from_integer(1),
        true,
    );
    assert!(
        matches!(result, Err(EditError::TooLong(_))),
        "an overflowing side rate must be a typed refusal"
    );
}

/// A validated project may carry an accepted extreme speed (its duration still
/// fits the rational grid). Gap trims/extend must refuse a source-bound
/// product that overflows instead of panicking inside `Ratio`.
#[test]
fn a_hostile_speed_gap_grow_refuses_instead_of_panicking() {
    let hostile_speed = Seconds::new(1_000_000_000_000_000_000, 1);
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Gap(Gap {
            duration: Seconds::from_integer(10),
        }),
        Segment::Clip(Clip {
            id: 2,
            asset: a,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(4),
            speed: hostile_speed,
            effects: Vec::new(),
            link: None,
        }),
    ];
    p.validate()
        .expect("the hostile speed is accepted by validation");
    assert!(
        matches!(
            extend_edge_on(&p, 0, 2, true, 0.5),
            Err(EditError::TooLong(_))
        ),
        "extend head across the gap must be a typed refusal"
    );
    assert!(
        matches!(
            absorb_outward_on(&p, 0, 2, true, 0.5),
            Err(EditError::TooLong(_))
        ),
        "absorb head across the gap must be a typed refusal"
    );
    assert!(
        matches!(trim_out_on(&p, 0, 0.5), Err(EditError::TooLong(_))),
        "trimming the gap out-edge toward the clip must be refused"
    );

    // Mirror: a hostile clip before a gap, trimming the gap's in-edge grows
    // its tail past the source bound.
    let mut q = Project::new();
    q.fps = Some(Seconds::from_integer(30));
    let (a, _) = q
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    q.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip {
            id: 1,
            asset: a,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(4),
            speed: hostile_speed,
            effects: Vec::new(),
            link: None,
        }),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(10),
        }),
    ];
    q.validate()
        .expect("the hostile speed is accepted by validation");
    assert!(
        matches!(trim_in_on(&q, 0, 9.5), Err(EditError::TooLong(_))),
        "trimming the gap in-edge back toward the clip must be refused"
    );
}

/// A hostile validated project whose boundary delta crosses two large coprime
/// denominators must refuse with `TooLong` before `Ratio` subtraction panics.
#[test]
fn a_hostile_speed_extend_with_coprime_gap_and_playhead_refuses_instead_of_panicking() {
    let tiny = Seconds::new(1, 1i64 << 62);
    let big = Seconds::from_integer(1i64 << 62);
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(7));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Gap(Gap { duration: tiny }),
        Segment::Clip(Clip {
            id: 2,
            asset: a,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(1),
            speed: big,
            effects: Vec::new(),
            link: None,
        }),
    ];
    p.validate().expect("the hostile fixture passes validation");
    assert!(
        matches!(
            extend_edge_on(&p, 0, 2, true, -1.0 / 3.0),
            Err(EditError::TooLong(_))
        ),
        "head extend across a coprime-denominator delta must be refused"
    );
    assert!(
        matches!(
            extend_edge_on(&p, 0, 2, false, 1.0 / 7.0),
            Err(EditError::TooLong(_))
        ),
        "tail extend across a coprime-denominator delta must be refused"
    );
}

/// A validated project may carry an extreme rational rate whose clip remains
/// representable while the transition retime's side-offset math overflows.
/// Retime must return a typed refusal rather than panicking in `Ratio`.
#[test]
fn retime_transition_refuses_a_hostile_denominator_instead_of_panicking() {
    let d = 2_000_000_033i64;
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip {
            id: 1,
            asset: a,
            asset_in: Seconds::new(1, 4_000_000_007),
            asset_out: Seconds::new(1, d),
            speed: Seconds::new(1, d),
            effects: Vec::new(),
            link: None,
        }),
        Segment::Transition(Transition {
            id: 2,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Clip {
                asset: a,
                src_in: Seconds::new(1, d),
                src_out: Seconds::new(2, d),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Black,
        }),
    ];
    p.validate().expect("the hostile fixture passes validation");
    p.invariants()
        .expect("the hostile fixture passes invariants");
    assert!(
        matches!(
            retime_transition_on(&p, 0, 0.5, Seconds::new(1, 30)),
            Err(EditError::TooLong(_))
        ),
        "an overflowing retime side offset must be a typed refusal"
    );
}

/// A clip<->clip transition retime must reach the incoming side and refuse a
/// hostile right-clip denominator with a typed error; the old raw duration
/// subtraction overflowed after both offsets succeeded.
#[test]
fn retime_incoming_side_refuses_a_hostile_denominator_instead_of_panicking() {
    let q = 2_000_000_033i64;
    let m = 1_000_000_007i64;
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Transition(Transition {
            id: 1,
            dur: Seconds::new(q - 1, q),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Black,
            b: TransitionSource::Clip {
                asset: a,
                src_in: Seconds::new(1, q),
                src_out: Seconds::from_integer(1),
                effects: Vec::new(),
                owner: None,
            },
        }),
        Segment::Clip(Clip {
            id: 2,
            asset: a,
            asset_in: Seconds::from_integer(1),
            asset_out: Seconds::new(2 * m - 1, m),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
    ];
    p.validate().expect("the hostile fixture passes validation");
    p.invariants()
        .expect("the hostile fixture passes invariants");
    assert!(
        matches!(
            retime_transition_on(&p, 0, 0.0, Seconds::new(1, 30)),
            Err(EditError::TooLong(_))
        ),
        "an overflowing incoming retime offset must be a typed refusal"
    );
}

/// Speed boundaries are defined once: transition-side rates use
/// `TransitionSource::checked_rate`, timeline→source spans use
/// `checked_source_span`, and TUI extend planning uses
/// `checked_offset_of_source` (covered in the TUI extend tests). This pins
/// the source-level invariant that keeps the definitions from drifting.
#[test]
fn speed_crossings_route_through_the_named_helpers() {
    let speed = include_str!("../speed.rs");
    assert!(speed.contains(".checked_rate(old_dur)"));
    assert!(!speed.contains("checked_div(\n                &checked_sub(src_out, src_in)"));
    assert!(!speed.contains("checked_mul(&new_dur, &rate)"));
    let clamp = include_str!("../clamp.rs");
    assert!(clamp.contains(".checked_rate(old_dur)"));
    let delete = include_str!("../clip/delete.rs");
    assert!(delete.contains(".checked_rate(t.dur)"));
    for (name, src) in [
        (
            "speed_audio.rs",
            include_str!("../../action/run/linked/speed_audio.rs"),
        ),
        (
            "blend_audio.rs",
            include_str!("../../action/run/linked/blend_audio.rs"),
        ),
        ("otio.rs", include_str!("../../otio.rs")),
    ] {
        assert!(src.contains("checked_source_span("), "{name}");
        for raw in [
            "&clip.speed)",
            "&old.speed)",
            "&current.speed)",
            "&left.speed)",
            "&right.speed)",
        ] {
            assert!(
                !src.contains(raw),
                "{name} still has a raw speed crossing: {raw}"
            );
        }
    }
    let otio = include_str!("../../otio.rs");
    assert!(!otio.contains("checked_mul(&dur, &speed)"));
    let transitions = include_str!("../transitions.rs");
    assert!(transitions.contains("checked_timeline_span("));
    for raw in [
        "checked_mul(&dur, &rate)",
        "checked_mul(&tr.dur, &rate)",
        "checked_mul(&start_shift, &rate)",
    ] {
        assert!(
            !transitions.contains(raw),
            "transitions.rs still scales a span by speed directly: {raw}"
        );
    }
    let blend = include_str!("../trim/blend.rs");
    assert!(blend.contains("checked_timeline_span("));
    assert!(!blend.contains("checked_mul(&blend.dur, &rate)"));
    let otio_export = include_str!("../../otio_export.rs");
    assert!(otio_export.contains(".checked_rate(tr.dur)"));
    assert!(!otio_export.contains("checked_div(&a_span, &tr.dur)"));
    assert!(!otio_export.contains("checked_div(&b_span, &tr.dur)"));
    assert!(!otio_export.contains("checked_mul(&b_rate, &out_offset)"));
    let model = include_str!("../../timeline/model.rs");
    assert!(model.contains(".checked_rate(t.dur)"));
    assert!(!model.contains("checked_div(&span, &t.dur)"));
}
