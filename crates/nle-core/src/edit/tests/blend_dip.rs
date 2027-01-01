//! A dip's kind and color survive the blend-shape edits that only move or
//! retime the blend (`trim_blend_on`, extend, `set_speed_on`).

use super::*;
use crate::time::Seconds;
use crate::timeline::{Rgb, Segment, TransitionKind};

fn color() -> Rgb {
    Rgb {
        r: 0x12,
        g: 0xab,
        b: 0xff,
    }
}

fn kind_after(p: &Project) -> TransitionKind {
    p.timeline
        .video_track()
        .unwrap()
        .segments
        .iter()
        .find_map(|s| match s {
            Segment::Transition(t) => Some(t.kind),
            _ => None,
        })
        .expect("the blend is still there")
}

fn dip_on_clip_pair() -> (Project, History) {
    let mut p = clip_pair();
    let mut h = History::default();
    let batch = add_transition_on(
        &p,
        0,
        3.0,
        TransitionKind::Dip { color: color() },
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    (p, h)
}

#[test]
fn a_dip_keeps_its_color_through_a_trim_beside_the_blend() {
    let (mut p, mut h) = dip_on_clip_pair();
    let batch = trim_at_on(&p, 0, 2.5, true, false).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(kind_after(&p), TransitionKind::Dip { color: color() });
}

#[test]
fn a_dip_keeps_its_color_through_an_extend_into_the_blend() {
    let (mut p, mut h) = dip_on_clip_pair();
    let batch = absorb_outward_on(&p, 0, 1, false, 2.5).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(kind_after(&p), TransitionKind::Dip { color: color() });
}

#[test]
fn a_dip_keeps_its_color_through_a_speed_change() {
    let (mut p, mut h) = dip_on_clip_pair();
    let batch = set_speed(&p, 1, Seconds::from_integer(2)).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(kind_after(&p), TransitionKind::Dip { color: color() });
    let dur = p
        .timeline
        .video_track()
        .unwrap()
        .segments
        .iter()
        .find_map(|s| match s {
            Segment::Transition(t) => Some(t.dur),
            _ => None,
        })
        .unwrap();
    assert!(dur > Seconds::from_integer(0), "the blend still exists");
    assert_eq!(kind_after(&p), TransitionKind::Dip { color: color() });
}
