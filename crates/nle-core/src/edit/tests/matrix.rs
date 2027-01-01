//! Remaining delete-a-side matrix rows: gap-left blends, the head-fade dd
//! mirror, lift-with-both-sides and the range/sync interaction.

use super::*;
use crate::time::Seconds;
use crate::timeline::{Clip, Gap, Segment, Transition, TransitionKind, TransitionSource};

fn clip(id: u32, asset: u32, ain: i64, aout: i64) -> Segment {
    Segment::Clip(Clip {
        id,
        asset,
        asset_in: Seconds::from_integer(ain),
        asset_out: Seconds::from_integer(aout),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })
}

fn gap_project() -> Project {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        Segment::Transition(Transition {
            id: 2,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Black,
            b: TransitionSource::Clip {
                asset: a,
                src_in: Seconds::from_integer(0),
                src_out: Seconds::from_integer(1),
                effects: Vec::new(),
                owner: None,
            },
        }),
        clip(3, a, 1, 2),
    ];
    p
}

#[test]
fn deleting_a_gap_left_of_a_blend_restores_the_clip_side() {
    for ripple in [false, true] {
        let mut p = gap_project();
        let mut h = History::default();
        let batch = if ripple {
            delete_ripple_on(&p, 0, 0.5)
        } else {
            delete_under_on(&p, 0, 0.5)
        }
        .expect("the gap beside the blend deletes");
        h.apply(&mut p, batch, 0).unwrap();
        let segs = &p.timeline.video_track().unwrap().segments;
        assert_eq!(segs.len(), 1, "ripple={ripple}: {segs:?}");
        assert!(
            matches!(&segs[0], Segment::Clip(c) if c.id == 3
                && c.asset_in == Seconds::from_integer(0)
                && c.asset_out == Seconds::from_integer(2)),
            "ripple={ripple}: the clip head is restored: {segs:?}"
        );
        assert_eq!(p.timeline.end(), Seconds::from_integer(2));
    }
}

#[test]
fn dd_on_a_clip_right_of_a_head_fade_joins_the_gap() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        clip(1, a, 0, 2),
    ];
    let mut h = History::default();
    let batch = add_transition_on(
        &p,
        0,
        1.0,
        TransitionKind::FadeBlack,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let before = p.timeline.end();
    let batch = delete_clip_by_id_on(&p, 0, 1).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(p.timeline.end(), before, "the fade span stays in the gap");
    assert!(
        matches!(&segs[..], [Segment::Gap(g)] if g.duration == before),
        "the gap, fade and clip span fuse into one gap: {segs:?}"
    );
}

#[test]
fn lifting_both_sides_of_a_transition_keeps_the_span_as_one_gap() {
    let mut p = clip_pair();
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
    let before = p.timeline.end();
    let batch = delete_range_on(&p, 0, 0, 2, false).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(
        segs.len(),
        1,
        "lifting both clips and the blend leaves one gap: {segs:?}"
    );
    assert!(matches!(&segs[0], Segment::Gap(g) if g.duration == before));
    assert_eq!(p.timeline.end(), before, "a lift keeps the timeline length");
}
