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
